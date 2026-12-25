//! Brushes: solid, hatch, texture, linear and path gradients.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Brushes ──────────────────────────────────────────────────────────────

fn edit_brush(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Brush) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Brush(b) => change(b).then_some(OK),
        _ => None,
    })
}

/// A brush's transform, to change.
fn brush_transform(b: &mut Brush) -> Option<&mut Matrix> {
    match b {
        Brush::Linear(l) => Some(&mut l.transform),
        Brush::Texture { transform, .. } => Some(transform),
        Brush::PathGradient(g) => Some(&mut g.transform),
        _ => None,
    }
}

fn blend_pairs(memory: &mut dyn GuestMemory, values: u64, positions: u64, count: u32) -> Vec<(f32, f32)> {
    let v = read_floats(memory, values, count);
    let p = read_floats(memory, positions, count);
    p.into_iter().zip(v).collect()
}

pub(super) fn brushes(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.h(0);
    let new_brush = |memory: &mut dyn GuestMemory, out: u64, b: Brush| {
        let handle = add(ctx, Object::Brush(b));
        write_handle(memory, out, handle)
    };
    Some(match name {
        "GdipCreateSolidFill" => new_brush(memory, a.p(1), Brush::Solid(a.u(0))),
        "GdipDeleteBrush" => status(matches!(remove(ctx, h), Some(Object::Brush(_)))),
        "GdipCloneBrush" => match brush_of(ctx, h) {
            Some(b) => new_brush(memory, a.p(1), b),
            None => INVALID_PARAMETER,
        },
        "GdipGetBrushType" => match brush_of(ctx, h) {
            Some(b) => {
                write_u32(memory, a.p(1), b.kind());
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipGetSolidFillColor" => match brush_of(ctx, h) {
            Some(Brush::Solid(c)) => {
                write_u32(memory, a.p(1), c);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetSolidFillColor" => edit_brush(ctx, h, |b| match b {
            Brush::Solid(c) => {
                *c = a.u(1);
                true
            }
            _ => false,
        }),
        // (style, fore, back, &brush)
        "GdipCreateHatchBrush" => {
            if a.u(0) > 52 {
                return Some(INVALID_PARAMETER);
            }
            new_brush(memory, a.p(3), Brush::Hatch { style: a.u(0), fore: a.u(1), back: a.u(2) })
        }
        "GdipGetHatchStyle" | "GdipGetHatchForegroundColor" | "GdipGetHatchBackgroundColor" => match brush_of(ctx, h) {
            Some(Brush::Hatch { style, fore, back }) => {
                write_u32(
                    memory,
                    a.p(1),
                    match name {
                        "GdipGetHatchStyle" => style,
                        "GdipGetHatchForegroundColor" => fore,
                        _ => back,
                    },
                );
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (point1, point2, colour1, colour2, wrap, &brush)
        "GdipCreateLineBrush" | "GdipCreateLineBrushI" => {
            let p = read_points(memory, a.p(0), 1, int).into_iter().chain(read_points(memory, a.p(1), 1, int)).collect::<Vec<_>>();
            if p.len() < 2 || p[0] == p[1] || a.u(4) == paint::WRAP_CLAMP {
                return Some(if p.len() < 2 || a.u(4) == paint::WRAP_CLAMP { INVALID_PARAMETER } else { OUT_OF_MEMORY });
            }
            let rect = RectF::bounding([p[0], p[1]]);
            let l = Linear { rect, colors: [a.u(2), a.u(3)], to_t: paint::t_between(p[0], p[1]), wrap: a.u(4), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.p(5), Brush::Linear(l))
        }
        // (rect, colour1, colour2, mode, wrap, &brush)
        "GdipCreateLineBrushFromRect" | "GdipCreateLineBrushFromRectI" => {
            let rect = read_rect(memory, a.p(0), int);
            if rect.w == 0.0 || rect.h == 0.0 || a.u(3) > 3 {
                return Some(if a.u(3) > 3 { INVALID_PARAMETER } else { OUT_OF_MEMORY });
            }
            let angle = [0.0, 90.0, 45.0, 135.0][a.u(3) as usize];
            let l = Linear { rect, colors: [a.u(1), a.u(2)], to_t: paint::t_at_angle(rect, angle, true), wrap: a.u(4), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.p(5), Brush::Linear(l))
        }
        // (rect, colour1, colour2, angle, scalable, wrap, &brush)
        "GdipCreateLineBrushFromRectWithAngle" | "GdipCreateLineBrushFromRectWithAngleI" => {
            let rect = read_rect(memory, a.p(0), int);
            if rect.w == 0.0 || rect.h == 0.0 {
                return Some(OUT_OF_MEMORY);
            }
            let l = Linear { rect, colors: [a.u(1), a.u(2)], to_t: paint::t_at_angle(rect, a.f(3), a.u(4) != 0), wrap: a.u(5), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.p(6), Brush::Linear(l))
        }
        "GdipSetLineColors" => edit_brush(ctx, h, |b| match b {
            Brush::Linear(l) => {
                l.colors = [a.u(1), a.u(2)];
                true
            }
            _ => false,
        }),
        "GdipGetLineColors" | "GdipGetLineRect" | "GdipGetLineRectI" | "GdipGetLineBlendCount" | "GdipGetLinePresetBlendCount"
        | "GdipGetLineWrapMode" | "GdipGetLineGammaCorrection" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                let out = a.p(1);
                match name {
                    "GdipGetLineColors" => {
                        let _ = memory.write_bytes_at(out, &[l.colors[0].to_le_bytes(), l.colors[1].to_le_bytes()].concat());
                    }
                    "GdipGetLineRect" | "GdipGetLineRectI" => write_rect(memory, out, l.rect, int),
                    "GdipGetLineBlendCount" => write_u32(memory, out, l.blend.len().max(1) as u32),
                    "GdipGetLinePresetBlendCount" => write_u32(memory, out, l.preset.len() as u32),
                    "GdipGetLineWrapMode" => write_u32(memory, out, l.wrap),
                    _ => write_u32(memory, out, u32::from(l.gamma)),
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (brush, factors, positions, count)
        "GdipSetLineBlend" | "GdipSetPathGradientBlend" => {
            if a.u(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let pairs = blend_pairs(memory, a.p(1), a.p(2), a.u(3));
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.blend = pairs;
                    l.preset.clear();
                    true
                }
                Brush::PathGradient(g) => {
                    g.blend = pairs;
                    g.preset.clear();
                    true
                }
                _ => false,
            })
        }
        "GdipGetLineBlend" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                let blend = if l.blend.is_empty() { vec![(1.0, 1.0)] } else { l.blend };
                if (a.u(3) as usize) < blend.len() {
                    return Some(INSUFFICIENT_BUFFER);
                }
                for (i, (p, f)) in blend.iter().enumerate() {
                    write_f32(memory, a.p(1) + 4 * i as u64, *f);
                    write_f32(memory, a.p(2) + 4 * i as u64, *p);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (brush, colours, positions, count)
        "GdipSetLinePresetBlend" | "GdipSetPathGradientPresetBlend" => {
            if a.u(3) < 2 {
                return Some(INVALID_PARAMETER);
            }
            let colors = read_u32s(memory, a.p(1), a.u(3));
            let positions = read_floats(memory, a.p(2), a.u(3));
            let preset: Vec<(f32, u32)> = positions.into_iter().zip(colors).collect();
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.preset = preset;
                    true
                }
                Brush::PathGradient(g) => {
                    g.preset = preset;
                    true
                }
                _ => false,
            })
        }
        "GdipGetLinePresetBlend" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                if l.preset.is_empty() || (a.u(3) as usize) < l.preset.len() {
                    return Some(if l.preset.is_empty() { GENERIC_ERROR } else { INSUFFICIENT_BUFFER });
                }
                for (i, (p, c)) in l.preset.iter().enumerate() {
                    write_u32(memory, a.p(1) + 4 * i as u64, *c);
                    write_f32(memory, a.p(2) + 4 * i as u64, *p);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetLineSigmaBlend" | "GdipSetLineLinearBlend" | "GdipSetPathGradientSigmaBlend" | "GdipSetPathGradientLinearBlend" => {
            let (focus, scale) = (a.f(1), a.f(2));
            if !(0.0..=1.0).contains(&focus) || !(0.0..=1.0).contains(&scale) {
                return Some(INVALID_PARAMETER);
            }
            let blend = if name.contains("Sigma") { paint::sigma_blend(focus, scale) } else { paint::linear_blend(focus, scale) };
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.blend = blend;
                    l.preset.clear();
                    true
                }
                Brush::PathGradient(g) => {
                    g.blend = blend;
                    g.preset.clear();
                    true
                }
                _ => false,
            })
        }
        "GdipSetLineWrapMode" | "GdipSetTextureWrapMode" | "GdipSetPathGradientWrapMode" => {
            let wrap = a.u(1);
            if wrap > paint::WRAP_CLAMP {
                return Some(INVALID_PARAMETER);
            }
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) if wrap != paint::WRAP_CLAMP => {
                    l.wrap = wrap;
                    true
                }
                Brush::Texture { wrap: w, .. } => {
                    *w = wrap;
                    true
                }
                Brush::PathGradient(g) => {
                    g.wrap = wrap;
                    true
                }
                Brush::Linear(_) => true,
                _ => false,
            })
        }
        "GdipSetLineGammaCorrection" | "GdipSetPathGradientGammaCorrection" => edit_brush(ctx, h, |b| match b {
            Brush::Linear(l) => {
                l.gamma = a.u(1) != 0;
                true
            }
            Brush::PathGradient(g) => {
                g.gamma = a.u(1) != 0;
                true
            }
            _ => false,
        }),
        "GdipSetLineTransform" | "GdipSetTextureTransform" | "GdipSetPathGradientTransform" => match matrix_of(ctx, a.h(1)) {
            Some(m) => edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = m).is_some()),
            None => INVALID_PARAMETER,
        },
        "GdipGetLineTransform" | "GdipGetTextureTransform" | "GdipGetPathGradientTransform" => {
            let Some(mut b) = brush_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let Some(m) = brush_transform(&mut b).copied() else { return Some(INVALID_PARAMETER) };
            edit(ctx, a.h(1), |o| match o {
                Object::Matrix(out) => {
                    *out = m;
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipResetLineTransform" | "GdipResetTextureTransform" | "GdipResetPathGradientTransform" => {
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = IDENTITY).is_some())
        }
        "GdipMultiplyLineTransform" | "GdipMultiplyTextureTransform" | "GdipMultiplyPathGradientTransform" => match matrix_of(ctx, a.h(1)) {
            Some(m) => edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&m, a.u(2) == 1)).is_some()),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateLineTransform" | "GdipScaleLineTransform" | "GdipTranslateTextureTransform" | "GdipScaleTextureTransform"
        | "GdipTranslatePathGradientTransform" | "GdipScalePathGradientTransform" => {
            let op = if name.contains("Translate") { Matrix::translate(a.f(1), a.f(2)) } else { Matrix::scale(a.f(1), a.f(2)) };
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&op, a.u(3) == 1)).is_some())
        }
        "GdipRotateLineTransform" | "GdipRotateTextureTransform" | "GdipRotatePathGradientTransform" => {
            let op = Matrix::rotate(a.f(1));
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&op, a.u(2) == 1)).is_some())
        }
        // ── Textures ──
        // (image, wrap, &brush)
        "GdipCreateTexture" => match image(ctx, memory, a.h(0)) {
            Some(mut b) => {
                b.external = None;
                b.lock = None;
                new_brush(memory, a.p(2), Brush::Texture { image: b, wrap: a.u(1), transform: IDENTITY })
            }
            None => INVALID_PARAMETER,
        },
        // (image, wrap or attributes, x, y, w, h, &brush)
        "GdipCreateTexture2" | "GdipCreateTexture2I" | "GdipCreateTextureIA" | "GdipCreateTextureIAI" => {
            let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
            let Some(b) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let Some(mut part) = crop(&b, RectF::new(n(2), n(3), n(4), n(5)), 0) else { return Some(OUT_OF_MEMORY) };
            let wrap = if name.contains("IA") {
                // (Attributes above 4 GiB are none of OTW's, #2225.)
                if a.h(1) == u32::MAX {
                    return Some(INVALID_PARAMETER);
                }
                match get(ctx, a.h(1)) {
                    Some(Object::Attributes(at)) => {
                        for p in &mut part.pixels {
                            *p = at.apply(*p);
                        }
                        at.wrap
                    }
                    _ => paint::WRAP_TILE,
                }
            } else {
                a.u(1)
            };
            new_brush(memory, a.p(6), Brush::Texture { image: part, wrap, transform: IDENTITY })
        }
        "GdipGetTextureImage" => match brush_of(ctx, h) {
            Some(Brush::Texture { image, .. }) => {
                let handle = add(ctx, Object::Image(image));
                write_handle(memory, a.p(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetTextureWrapMode" | "GdipGetPathGradientWrapMode" => match brush_of(ctx, h) {
            Some(Brush::Texture { wrap, .. }) => {
                write_u32(memory, a.p(1), wrap);
                OK
            }
            Some(Brush::PathGradient(g)) => {
                write_u32(memory, a.p(1), g.wrap);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // ── Path gradients ──
        // (points, count, wrap, &brush)
        // (points, count, wrap, &brush), or (path, &brush): the centre the
        // mean of the points (a path's own points, a curve's control
        // points and a closed figure's repeated end too, as Windows takes
        // it: an ellipse in (0, 0, 100, 50) has its centre at 700/13, 25);
        // black in the middle of points, white in the middle of a path,
        // which clamps and has each figure's curves for its boundary.
        "GdipCreatePathGradient" | "GdipCreatePathGradientI" | "GdipCreatePathGradientFromPath" => {
            let from_path = name == "GdipCreatePathGradientFromPath";
            let (points, boundary, wrap, out) = if from_path {
                let Some(p) = path_of(ctx, a.h(0)) else { return Some(if a.p(1) == 0 { INVALID_PARAMETER } else { OUT_OF_MEMORY }) };
                let boundary = p.flatten_tagged(0.25);
                (p.points, boundary, paint::WRAP_CLAMP, a.p(1))
            } else {
                (read_points(memory, a.p(0), a.u(1), int), Vec::new(), a.u(2), a.p(3))
            };
            if out == 0 {
                return Some(INVALID_PARAMETER);
            }
            if points.len() < 2 {
                return Some(OUT_OF_MEMORY);
            }
            let center = (points.iter().map(|p| p.0).sum::<f32>() / points.len() as f32, points.iter().map(|p| p.1).sum::<f32>() / points.len() as f32);
            let center_color = if from_path { 0xFFFF_FFFF } else { 0xFF00_0000 };
            let g = PathGradient { points, boundary, center, center_color, surround: vec![0xFFFF_FFFF], wrap, transform: IDENTITY, blend: vec![], preset: vec![], focus: (0.0, 0.0), gamma: false };
            new_brush(memory, out, Brush::PathGradient(g))
        }
        "GdipSetPathGradientCenterColor" => edit_brush(ctx, h, |b| match b {
            Brush::PathGradient(g) => {
                g.center_color = a.u(1);
                true
            }
            _ => false,
        }),
        "GdipSetPathGradientCenterPoint" | "GdipSetPathGradientCenterPointI" => {
            let Some(&p) = read_points(memory, a.p(1), 1, int).first() else { return Some(INVALID_PARAMETER) };
            edit_brush(ctx, h, |b| match b {
                Brush::PathGradient(g) => {
                    g.center = p;
                    true
                }
                _ => false,
            })
        }
        // (brush, colours, &count)
        "GdipSetPathGradientSurroundColorsWithCount" => {
            let count = read_dword(memory, a.p(2)).unwrap_or(0);
            let colors = read_u32s(memory, a.p(1), count);
            edit_brush(ctx, h, |b| match b {
                Brush::PathGradient(g) if count >= 1 && count as usize <= g.points.len() => {
                    g.surround = colors;
                    true
                }
                _ => false,
            })
        }
        "GdipSetPathGradientFocusScales" => edit_brush(ctx, h, |b| match b {
            Brush::PathGradient(g) => {
                g.focus = (a.f(1), a.f(2));
                true
            }
            _ => false,
        }),
        "GdipGetPathGradientCenterColor" | "GdipGetPathGradientCenterPoint" | "GdipGetPathGradientCenterPointI" | "GdipGetPathGradientRect"
        | "GdipGetPathGradientRectI" | "GdipGetPathGradientPointCount" | "GdipGetPathGradientSurroundColorCount"
        | "GdipGetPathGradientSurroundColorsWithCount" | "GdipGetPathGradientFocusScales" | "GdipGetPathGradientGammaCorrection" => {
            match brush_of(ctx, h) {
                Some(Brush::PathGradient(g)) => {
                    let out = a.p(1);
                    match name {
                        "GdipGetPathGradientCenterColor" => write_u32(memory, out, g.center_color),
                        "GdipGetPathGradientCenterPoint" | "GdipGetPathGradientCenterPointI" => write_points(memory, out, &[g.center], int),
                        "GdipGetPathGradientRect" | "GdipGetPathGradientRectI" => write_rect(memory, out, RectF::bounding(g.points.iter().copied()), int),
                        "GdipGetPathGradientPointCount" | "GdipGetPathGradientSurroundColorCount" => write_u32(memory, out, g.points.len() as u32),
                        "GdipGetPathGradientFocusScales" => {
                            write_f32(memory, out, g.focus.0);
                            write_f32(memory, a.p(2), g.focus.1);
                        }
                        "GdipGetPathGradientGammaCorrection" => write_u32(memory, out, u32::from(g.gamma)),
                        _ => {
                            let count = read_dword(memory, a.p(2)).unwrap_or(0) as usize;
                            if count < g.surround.len() {
                                return Some(INSUFFICIENT_BUFFER);
                            }
                            for (i, c) in g.surround.iter().enumerate() {
                                write_u32(memory, out + 4 * i as u64, *c);
                            }
                            write_u32(memory, a.p(2), g.surround.len() as u32);
                        }
                    }
                    OK
                }
                _ => INVALID_PARAMETER,
            }
        }
        _ => return None,
    })
}
