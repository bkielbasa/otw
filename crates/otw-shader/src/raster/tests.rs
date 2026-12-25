use super::texture::{address, gather_2d, sample_2d, Address, Sampler};
use super::*;

fn v(x: f32, y: f32, values: &[f32]) -> Vertex {
    Vertex::new([x, y, 0.5, 1.0], values.to_vec())
}

/// Each pixel's number of fragments.
fn coverage(setup: &Setup, triangles: &[[Vertex; 3]]) -> Vec<u32> {
    let w = ((setup.viewport.x + setup.viewport.width) as i32).max(setup.clip.x1) as usize;
    let h = ((setup.viewport.y + setup.viewport.height) as i32).max(setup.clip.y1) as usize;
    let mut hits = vec![0u32; w * h];
    for t in triangles {
        triangle(setup, [&t[0], &t[1], &t[2]], 0, &mut |f| hits[f.y as usize * w + f.x as usize] += 1);
    }
    hits
}

#[test]
fn two_triangles_of_a_quad_cover_each_pixel_once() {
    let setup = Setup::new(Convention::Direct3D, 16, 12);
    let (a, b, c, d) = (v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(1.0, -1.0, &[]), v(-1.0, -1.0, &[]));
    let hits = coverage(&setup, &[[a.clone(), b, c.clone()], [a, c, d]]);
    assert!(hits.iter().all(|&n| n == 1), "{hits:?}");
}

#[test]
fn a_shared_diagonal_edge_is_drawn_once_whatever_the_winding() {
    let setup = Setup::new(Convention::OpenGl, 9, 7);
    let (a, b, c, d) = (v(-0.7, 0.9, &[]), v(0.8, 0.6, &[]), v(0.3, -0.8, &[]), v(-0.9, -0.4, &[]));
    // Opposite windings: the shared edge a-c is still covered once.
    let hits = coverage(&setup, &[[a.clone(), b, c.clone()], [c, a, d]]);
    assert!(hits.iter().all(|&n| n <= 1), "{hits:?}");
    assert!(hits.iter().filter(|&&n| n == 1).count() > 20);
}

#[test]
fn a_triangle_covers_about_its_area() {
    // A right triangle over half of a 20x20 target.
    let setup = Setup::new(Convention::Direct3D, 20, 20);
    let hits = coverage(&setup, &[[v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(-1.0, -1.0, &[])]]);
    let count: u32 = hits.iter().sum();
    // 20*20/2 = 200, the diagonal's pixel centres decided by the fill rule.
    assert!((190..=210).contains(&count), "{count}");
    // Top-left pixel in, bottom-right out.
    assert_eq!(hits[0], 1);
    assert_eq!(hits[20 * 20 - 1], 0);
}

#[test]
fn back_faces_are_culled_by_the_front_winding() {
    let mut setup = Setup::new(Convention::Direct3D, 8, 8);
    setup.cull = Cull::Back;
    setup.front_ccw = false;
    // Clockwise on the screen (y down): top-left, top-right, bottom-left.
    let clockwise = [v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(-1.0, -1.0, &[])];
    let counter = [v(-1.0, 1.0, &[]), v(-1.0, -1.0, &[]), v(1.0, 1.0, &[])];
    assert!(coverage(&setup, &[clockwise.clone()]).iter().sum::<u32>() > 0);
    assert_eq!(coverage(&setup, &[counter.clone()]).iter().sum::<u32>(), 0);
    // OpenGL's default: counter-clockwise faces front.
    setup.front_ccw = true;
    assert_eq!(coverage(&setup, &[clockwise]).iter().sum::<u32>(), 0);
    assert!(coverage(&setup, &[counter]).iter().sum::<u32>() > 0);
}

#[test]
fn front_facing_is_reported() {
    let setup = Setup::new(Convention::OpenGl, 4, 4);
    let counter = [v(-1.0, 1.0, &[]), v(-1.0, -1.0, &[]), v(1.0, 1.0, &[])];
    let mut fronts = Vec::new();
    triangle(&setup, [&counter[0], &counter[1], &counter[2]], 0, &mut |f| fronts.push(f.front));
    assert!(!fronts.is_empty() && fronts.iter().all(|&f| f));
}

#[test]
fn values_interpolate_across_the_triangle() {
    // A quad with u = 0 on the left, 1 on the right: each pixel's u is
    // its centre's x / width.
    let setup = Setup::new(Convention::Direct3D, 10, 2);
    let (a, b, c, d) = (v(-1.0, 1.0, &[0.0]), v(1.0, 1.0, &[1.0]), v(1.0, -1.0, &[1.0]), v(-1.0, -1.0, &[0.0]));
    for t in [[&a, &b, &c], [&a, &c, &d]] {
        triangle(&setup, t, 0, &mut |f| {
            let expected = (f.x as f32 + 0.5) / 10.0;
            assert!((f.values[0] - expected).abs() < 1e-4, "{} at {}", f.values[0], f.x);
        });
    }
}

#[test]
fn interpolation_is_perspective_correct() {
    // An edge going away: w 1 at the left, 3 at the right. Halfway on the
    // screen is a quarter of the way in u (1/w weighting).
    let setup = Setup::new(Convention::Direct3D, 100, 1);
    let left = |y: f32| Vertex::new([-1.0, y, 0.0, 1.0], vec![0.0]);
    let right = |y: f32| Vertex::new([3.0, 3.0 * y, 0.0, 3.0], vec![1.0]);
    let mut at_middle = None;
    for t in [[left(1.0), right(1.0), right(-1.0)], [left(1.0), right(-1.0), left(-1.0)]] {
        triangle(&setup, [&t[0], &t[1], &t[2]], 0, &mut |f| {
            if f.x == 50 {
                at_middle = Some(f.values[0]);
            }
        });
    }
    let u = at_middle.expect("the middle pixel is drawn");
    assert!((u - 0.25).abs() < 0.02, "{u}");
}

#[test]
fn flat_values_come_from_the_provoking_vertex() {
    let mut setup = Setup::new(Convention::OpenGl, 6, 6);
    setup.flat = vec![true];
    let t = [v(-1.0, 1.0, &[1.0]), v(-1.0, -1.0, &[2.0]), v(1.0, 1.0, &[3.0])];
    triangle(&setup, [&t[0], &t[1], &t[2]], 2, &mut |f| assert_eq!(f.values[0], 3.0));
}

#[test]
fn depth_follows_the_convention() {
    let gl = Setup::new(Convention::OpenGl, 2, 2);
    let d3d = Setup::new(Convention::Direct3D, 2, 2);
    let at = |z: f32| [Vertex::new([-1.0, 1.0, z, 1.0], vec![]), Vertex::new([3.0, 1.0, z, 1.0], vec![]), Vertex::new([-1.0, -3.0, z, 1.0], vec![])];
    let depth = |setup: &Setup, z: f32| {
        let t = at(z);
        let mut seen = None;
        triangle(setup, [&t[0], &t[1], &t[2]], 0, &mut |f| seen = Some(f.z));
        seen
    };
    assert_eq!(depth(&gl, 0.0), Some(0.5));
    assert_eq!(depth(&gl, -1.0), Some(0.0));
    assert_eq!(depth(&d3d, 0.0), Some(0.0));
    assert_eq!(depth(&d3d, 0.5), Some(0.5));
    // Behind the near plane: clipped away.
    assert_eq!(depth(&d3d, -0.5), None);
    assert_eq!(depth(&gl, 1.5), None);
}

#[test]
fn a_triangle_through_the_near_plane_is_clipped_not_lost() {
    let setup = Setup::new(Convention::Direct3D, 16, 16);
    // One corner behind the eye (w < 0), two in front.
    let t = [
        Vertex::new([-0.5, -0.5, 0.5, 1.0], vec![]),
        Vertex::new([0.5, -0.5, 0.5, 1.0], vec![]),
        Vertex::new([0.0, 2.0, -2.0, -1.0], vec![]),
    ];
    let mut count = 0;
    triangle(&setup, [&t[0], &t[1], &t[2]], 0, &mut |f| {
        assert!(f.z >= 0.0 && f.z <= 1.0);
        count += 1;
    });
    assert!(count > 0);
}

#[test]
fn drawing_stays_inside_the_clip_rectangle() {
    let mut setup = Setup::new(Convention::Direct3D, 16, 16);
    setup.clip = Rect::new(4, 5, 8, 9);
    let hits = coverage(&setup, &[[v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(-1.0, -1.0, &[])], [v(1.0, 1.0, &[]), v(1.0, -1.0, &[]), v(-1.0, -1.0, &[])]]);
    for y in 0..16 {
        for x in 0..16 {
            let inside = (4..8).contains(&x) && (5..9).contains(&y);
            assert_eq!(hits[y * 16 + x] > 0, inside, "({x}, {y})");
        }
    }
}

#[test]
fn the_viewport_places_the_picture() {
    let mut setup = Setup::new(Convention::Direct3D, 16, 16);
    setup.viewport = Viewport { x: 8.0, y: 0.0, width: 8.0, height: 8.0, min_depth: 0.0, max_depth: 1.0 };
    let hits = coverage(&setup, &[[v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(1.0, -1.0, &[])], [v(-1.0, 1.0, &[]), v(1.0, -1.0, &[]), v(-1.0, -1.0, &[])]]);
    for y in 0..16 {
        for x in 0..16 {
            assert_eq!(hits[y * 16 + x], u32::from(x >= 8 && y < 8), "({x}, {y})");
        }
    }
}

#[test]
fn lines_and_points_draw_pixels() {
    let setup = Setup::new(Convention::OpenGl, 10, 10);
    let mut pixels = Vec::new();
    line(&setup, &v(-1.0, 0.1, &[0.0]), &v(1.0, 0.1, &[1.0]), 1, &mut |f| pixels.push((f.x, f.y, f.values[0])));
    assert_eq!(pixels.len(), 10);
    assert!(pixels.iter().all(|p| p.1 == 4));
    assert!(pixels[0].2 < 0.1 && pixels[9].2 > 0.9);
    let mut dots = 0;
    point(&setup, &v(0.0, 0.0, &[]), 3.0, &mut |_| dots += 1);
    assert_eq!(dots, 9);
}

#[test]
fn wireframe_draws_only_edges() {
    let mut setup = Setup::new(Convention::Direct3D, 20, 20);
    let t = [v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(-1.0, -1.0, &[])];
    let solid: u32 = coverage(&setup, &[t.clone()]).iter().sum();
    setup.wireframe = true;
    let edges: u32 = coverage(&setup, &[t]).iter().sum();
    assert!(edges > 0 && edges < solid / 2, "{edges} of {solid}");
}

#[test]
fn comparisons() {
    assert!(Compare::Less.test(0.2, 0.5));
    assert!(!Compare::Less.test(0.5, 0.5));
    assert!(Compare::LessEqual.test(0.5, 0.5));
    assert!(Compare::Greater.test(0.6, 0.5));
    assert!(!Compare::Never.test(0.0, 1.0));
    assert_eq!(Compare::from_index(0x201), Compare::Less); // GL_LESS
    assert_eq!(Compare::from_index(0x203), Compare::LessEqual); // GL_LEQUAL
    // D3D11_COMPARISON_LESS is 2: its index is one less.
    assert_eq!(Compare::from_index(2 - 1), Compare::Less);
}

#[test]
fn alpha_blending_and_write_masks() {
    let blend = Blend {
        enabled: true,
        src_rgb: Factor::SrcAlpha,
        dst_rgb: Factor::InvSrcAlpha,
        src_alpha: Factor::One,
        dst_alpha: Factor::InvSrcAlpha,
        ..Blend::default()
    };
    let out = blend.apply([1.0, 0.0, 0.0, 0.25], [0.0, 0.0, 1.0, 1.0], [0.0; 4]);
    assert_eq!(out, [0.25, 0.0, 0.75, 1.0]);
    let additive = Blend { enabled: true, src_rgb: Factor::One, dst_rgb: Factor::One, ..Blend::default() };
    assert_eq!(additive.apply([0.5, 0.5, 0.5, 1.0], [0.25, 0.25, 0.25, 0.0], [0.0; 4])[0], 0.75);
    let masked = Blend { write_mask: 0b0101, ..Blend::default() };
    assert_eq!(masked.apply([1.0, 1.0, 1.0, 1.0], [0.0, 0.5, 0.0, 0.5], [0.0; 4]), [1.0, 0.5, 1.0, 0.5]);
    let min = Blend { enabled: true, op_rgb: BlendOp::Min, op_alpha: BlendOp::Max, ..Blend::default() };
    assert_eq!(min.apply([0.2, 0.8, 0.5, 0.1], [0.4, 0.4, 0.4, 0.9], [0.0; 4]), [0.2, 0.4, 0.4, 0.9]);
    let constant = Blend { enabled: true, src_rgb: Factor::Constant, dst_rgb: Factor::Zero, ..Blend::default() };
    assert_eq!(constant.apply([1.0; 4], [0.0; 4], [0.5, 0.25, 1.0, 1.0])[..3], [0.5, 0.25, 1.0]);
}

#[test]
fn dual_source_factors_read_the_second_colour() {
    let blend = Blend { enabled: true, src_rgb: Factor::One, dst_rgb: Factor::InvSrc1Color, src_alpha: Factor::Src1Alpha, dst_alpha: Factor::Zero, ..Blend::default() };
    assert!(blend.dual_source());
    let out = blend.apply_dual([0.0, 0.0, 0.0, 1.0], [0.25, 0.5, 1.0, 0.5], [1.0, 1.0, 1.0, 1.0], [0.0; 4]);
    assert_eq!(out, [0.75, 0.5, 0.0, 0.5]);
    assert!(!Blend { enabled: true, ..Blend::default() }.dual_source());
}

#[test]
fn colours_pack_and_unpack() {
    assert_eq!(pack_argb([1.0, 0.0, 0.5, 1.0]), 0xFFFF_0080);
    assert_eq!(pack_argb([2.0, -1.0, 0.0, 0.0]), 0x00FF_0000);
    assert_eq!(unpack_argb(0x80FF_0000), [1.0, 0.0, 0.0, 128.0 / 255.0]);
}

#[test]
fn texture_addressing() {
    assert_eq!(address(-1, 4, Address::Wrap), Some(3));
    assert_eq!(address(5, 4, Address::Wrap), Some(1));
    assert_eq!(address(-1, 4, Address::Clamp), Some(0));
    assert_eq!(address(9, 4, Address::Clamp), Some(3));
    assert_eq!(address(4, 4, Address::Mirror), Some(3));
    assert_eq!(address(-1, 4, Address::Mirror), Some(0));
    assert_eq!(address(4, 4, Address::Border), None);
    assert_eq!(address(-3, 4, Address::MirrorOnce), Some(2));
}

#[test]
fn nearest_and_bilinear_sampling() {
    // 2x1: black, white.
    let fetch = |x: i32, _y: i32| if x == 0 { [0.0; 4] } else { [1.0; 4] };
    let nearest = Sampler { linear: false, address_u: Address::Clamp, address_v: Address::Clamp, border: [0.0; 4] };
    assert_eq!(sample_2d(&nearest, 2, 1, 0.2, 0.5, &fetch)[0], 0.0);
    assert_eq!(sample_2d(&nearest, 2, 1, 0.8, 0.5, &fetch)[0], 1.0);
    let linear = Sampler { linear: true, ..nearest };
    assert!((sample_2d(&linear, 2, 1, 0.5, 0.5, &fetch)[0] - 0.5).abs() < 1e-6);
    // Texel centres sample exactly.
    assert_eq!(sample_2d(&linear, 2, 1, 0.25, 0.5, &fetch)[0], 0.0);
    let border = Sampler { linear: false, address_u: Address::Border, address_v: Address::Border, border: [0.0, 1.0, 0.0, 1.0] };
    assert_eq!(sample_2d(&border, 2, 1, 1.5, 0.5, &fetch), [0.0, 1.0, 0.0, 1.0]);
}

/// Each pixel's covered samples, ORed over the triangles, and how many
/// times each sample was covered in all.
fn sample_coverage(setup: &Setup, triangles: &[[Vertex; 3]]) -> (Vec<u32>, Vec<u32>) {
    let (w, h) = (setup.clip.x1 as usize, setup.clip.y1 as usize);
    let n = setup.samples as usize;
    let (mut masks, mut counts) = (vec![0u32; w * h], vec![0u32; w * h * n]);
    for t in triangles {
        triangle(setup, [&t[0], &t[1], &t[2]], 0, &mut |f| {
            let at = f.y as usize * w + f.x as usize;
            masks[at] |= f.mask;
            for k in 0..n {
                if f.mask & (1 << k) != 0 {
                    counts[at * n + k] += 1;
                }
            }
        });
    }
    (masks, counts)
}

#[test]
fn multisampling_covers_each_sample_by_the_fill_rule() {
    // A 4 x 4 target cut by its diagonal (top-left to bottom-right).
    let mut setup = Setup::new(Convention::OpenGl, 4, 4);
    setup.samples = 4;
    let (a, b, c, d) = (v(-1.0, 1.0, &[]), v(1.0, 1.0, &[]), v(1.0, -1.0, &[]), v(-1.0, -1.0, &[]));
    let (masks, _) = sample_coverage(&setup, &[[a.clone(), b.clone(), c.clone()]]);
    // Above the diagonal all four; on it, the samples right of x = y
    // (0: (0.375, 0.125) and 1: (0.875, 0.375)); below it none.
    assert_eq!(masks[1], 0b1111);
    assert_eq!(masks[5], 0b0011);
    assert_eq!(masks[4], 0);
    // The two triangles of the square cover each sample exactly once.
    let (masks, counts) = sample_coverage(&setup, &[[a.clone(), b, c.clone()], [a, c, d]]);
    assert!(masks.iter().all(|&m| m == 0b1111), "{masks:?}");
    assert!(counts.iter().all(|&n| n == 1), "{counts:?}");
}

#[test]
fn one_sample_is_every_sample_and_depth_slopes_come_with_many() {
    let setup = Setup::new(Convention::OpenGl, 4, 4);
    let mut slopes = Vec::new();
    let tilted = [Vertex::new([-1.0, -1.0, -1.0, 1.0], vec![]), Vertex::new([1.0, -1.0, 1.0, 1.0], vec![]), Vertex::new([-1.0, 1.0, -1.0, 1.0], vec![])];
    triangle(&setup, [&tilted[0], &tilted[1], &tilted[2]], 0, &mut |f| {
        assert_eq!(f.mask, ALL_SAMPLES);
        slopes.push(f.dz);
    });
    assert!(slopes.iter().all(|d| *d == [0.0; 2]));
    let mut setup = setup;
    setup.samples = 2;
    triangle(&setup, [&tilted[0], &tilted[1], &tilted[2]], 0, &mut |f| {
        // Depth from 0 at the left to 1 at the right of 4 pixels.
        assert!((f.dz[0] - 0.25).abs() < 1e-5 && f.dz[1].abs() < 1e-5, "{:?}", f.dz);
    });
    assert_eq!(sample_positions(1), &[(0.5, 0.5)]);
    assert_eq!(sample_positions(4).len(), 4);
}

#[test]
fn gather_returns_a_bilinear_samples_four_texels_counterclockwise_from_the_bottom_left() {
    // Texel (x, y) holds x + 10y.
    let fetch = |x: i32, y: i32| [(x + 10 * y) as f32; 4];
    let s = Sampler { linear: true, address_u: Address::Wrap, address_v: Address::Clamp, border: [0.0; 4] };
    // The middle of a 4x4 texture: texels 1 and 2 across and down.
    let texels = gather_2d(&s, 4, 4, 0.5, 0.5, &fetch).map(|t| t[0]);
    assert_eq!(texels, [21.0, 22.0, 12.0, 11.0]);
    // At the bottom right corner u wraps to column 0 and v clamps.
    let texels = gather_2d(&s, 4, 4, 1.0, 1.0, &fetch).map(|t| t[0]);
    assert_eq!(texels, [33.0, 30.0, 30.0, 33.0]);
}

/// Each fragment's (x, y, depth) of a triangle tilted in depth: 0.2 at
/// the left of an 8x8 target, 0.8 at the right (0.075 a pixel).
fn tilted_depths(setup: &Setup) -> Vec<(i32, i32, f32)> {
    let corner = |x: f32, y: f32| Vertex::new([x, y, if x < 0.0 { 0.2 } else { 0.8 }, 1.0], vec![]);
    let t = [corner(-1.0, 1.0), corner(1.0, 1.0), corner(-1.0, -1.0)];
    let mut out = Vec::new();
    triangle(setup, [&t[0], &t[1], &t[2]], 0, &mut |f| out.push((f.x, f.y, f.z)));
    out
}

#[test]
fn a_slope_scaled_bias_moves_a_tilted_triangle_by_its_slope() {
    let plain = Setup::new(Convention::Direct3D, 8, 8);
    let before = tilted_depths(&plain);
    assert!(!before.is_empty());
    let shifted = |setup: &Setup| tilted_depths(setup).iter().zip(&before).map(|(a, b)| a.2 - b.2).collect::<Vec<f32>>();
    // Twice the slope.
    let sloped = Setup { slope_bias: 2.0, ..plain.clone() };
    assert!(shifted(&sloped).iter().all(|d| (d - 0.15).abs() < 1e-5), "{:?}", shifted(&sloped));
    // A constant bias on top, then clamped either way.
    let both = Setup { depth_bias: 0.01, ..sloped.clone() };
    assert!(shifted(&both).iter().all(|d| (d - 0.16).abs() < 1e-5));
    let clamped = Setup { bias_clamp: 0.1, ..both.clone() };
    assert!(shifted(&clamped).iter().all(|d| (d - 0.1).abs() < 1e-5));
    let below = Setup { slope_bias: -2.0, bias_clamp: -0.05, ..plain.clone() };
    assert!(shifted(&below).iter().all(|d| (d + 0.05).abs() < 1e-5));
    // A negative clamp leaves a positive bias alone.
    let other_way = Setup { bias_clamp: -0.05, ..both };
    assert!(shifted(&other_way).iter().all(|d| (d - 0.16).abs() < 1e-5));
    // The same pixels, only deeper.
    assert_eq!(tilted_depths(&sloped).iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(), before.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>());
}

#[test]
fn a_float_depth_bias_counts_steps_of_the_largest_depth() {
    // 2^(e - 23) for the exponent e of the largest depth.
    assert_eq!(float_step(1.0), 2f32.powi(-23));
    assert_eq!(float_step(0.8), 2f32.powi(-24));
    assert_eq!(float_step(0.5), 2f32.powi(-24));
    assert_eq!(float_step(0.4999), 2f32.powi(-25));
    assert_eq!(float_step(2f32.powi(-120)), 2f32.powi(-143));
    assert_eq!(float_step(0.0), f32::from_bits(1));
    let setup = Setup { depth_bias: 1000.0, float_bias: true, ..Setup::new(Convention::Direct3D, 8, 8) };
    assert_eq!(depth_offset(&setup, 0.8, 0.0), 1000.0 * 2f32.powi(-24));
    assert_eq!(depth_offset(&setup, 0.3, 0.0), 1000.0 * 2f32.powi(-25));
    // The tilted triangle's largest depth is 0.8: all of it moves by
    // the same 1000 steps of 2^-24.
    let before = tilted_depths(&Setup::new(Convention::Direct3D, 8, 8));
    let after = tilted_depths(&setup);
    assert!(after.iter().zip(&before).all(|(a, b)| (a.2 - b.2 - 1000.0 * 2f32.powi(-24)).abs() < 3e-7));
}

#[test]
fn a_triangle_rasterizes_without_allocating() {
    // Every band of a split draw rasterizes the draw's triangles; their
    // fragments' values were a heap allocation a triangle, and the flat
    // values a copy (#390). Up to 128 values they live on the stack.
    let mut setup = Setup::new(Convention::Direct3D, 64, 64);
    setup.flat = vec![false, true];
    let v = |x: f32, y: f32, n: usize| Vertex::new([x, y, 0.5, 1.0], (0..n).map(|i| i as f32 + x).collect());
    for n in [0, 2, 56, Values::STACK] {
        let (a, b, c) = (v(-1.0, 1.0, n), v(1.0, 1.0, n), v(-1.0, -1.0, n));
        let mut fragments = 0;
        let ((), made) = crate::platform::sized::TestHeap::counted(|| triangle(&setup, [&a, &b, &c], 0, &mut |f| {
            assert_eq!(f.values.len(), n);
            fragments += 1;
        }));
        assert!(fragments > 1000, "{fragments}");
        assert_eq!(made, 0, "{n} values");
        // A clipped triangle makes its polygon, as before, and a line
        // still draws.
        let ((), _) = crate::platform::sized::TestHeap::counted(|| line(&setup, &a, &b, 0, &mut |f| assert_eq!(f.values.len(), n)));
    }
    // More values than the stack holds: still drawn, on the heap.
    let n = Values::STACK + 4;
    let (a, b, c) = (v(-1.0, 1.0, n), v(1.0, 1.0, n), v(-1.0, -1.0, n));
    let mut last = Vec::new();
    triangle(&setup, [&a, &b, &c], 0, &mut |f| last = f.values.to_vec());
    assert_eq!(last.len(), n);
    assert_eq!(last[1], a.values[1], "flat from the provoking vertex");
}

#[test]
fn unpacked_bytes_are_their_quotients_by_255() {
    // The table (#2202) holds what the division gives, bit for bit.
    for byte in 0..=255u32 {
        let c = byte << 24 | (255 - byte) << 16 | (byte ^ 0x5A) << 8 | byte;
        let want = [(255 - byte) as f32 / 255.0, (byte ^ 0x5A) as f32 / 255.0, byte as f32 / 255.0, byte as f32 / 255.0];
        assert_eq!(unpack_argb(c).map(f32::to_bits), want.map(f32::to_bits), "{byte}");
    }
}
