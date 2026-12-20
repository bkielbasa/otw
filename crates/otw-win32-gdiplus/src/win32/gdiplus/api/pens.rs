//! Pens and custom line caps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Pens ─────────────────────────────────────────────────────────────────

fn edit_pen(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Pen) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Pen(p) => change(p).then_some(OK),
        _ => None,
    })
}

pub(super) fn pens(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        // (colour or brush, width, unit, &pen)
        "GdipCreatePen1" | "GdipCreatePen2" => {
            let brush = if name == "GdipCreatePen1" {
                Brush::Solid(a.u(0))
            } else {
                match brush_of(ctx, a.u(0)) {
                    Some(b) => b,
                    None => return Some(INVALID_PARAMETER),
                }
            };
            let pen = Pen { stroke: Stroke { width: a.f(1), ..Stroke::default() }, brush, unit: a.u(2), transform: IDENTITY };
            let handle = add(ctx, Object::Pen(pen));
            write_handle(memory, a.u(3), handle)
        }
        "GdipClonePen" => match pen_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Pen(p));
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipDeletePen" => status(matches!(remove(ctx, h), Some(Object::Pen(_)))),
        "GdipGetPenColor" | "GdipGetPenWidth" | "GdipGetPenUnit" | "GdipGetPenStartCap" | "GdipGetPenEndCap" | "GdipGetPenDashCap197819"
        | "GdipGetPenLineJoin" | "GdipGetPenMiterLimit" | "GdipGetPenDashStyle" | "GdipGetPenDashOffset" | "GdipGetPenDashCount"
        | "GdipGetPenMode" | "GdipGetPenFillType" | "GdipGetPenCompoundCount" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let out = a.u(1);
            let s = &p.stroke;
            match name {
                "GdipGetPenColor" => match p.brush {
                    Brush::Solid(c) => write_u32(memory, out, c),
                    _ => return Some(INVALID_PARAMETER),
                },
                "GdipGetPenWidth" => write_f32(memory, out, s.width),
                "GdipGetPenMiterLimit" => write_f32(memory, out, s.miter_limit),
                "GdipGetPenDashOffset" => write_f32(memory, out, s.dash_offset),
                _ => write_u32(
                    memory,
                    out,
                    match name {
                        "GdipGetPenUnit" => p.unit,
                        "GdipGetPenStartCap" => s.start_cap,
                        "GdipGetPenEndCap" => s.end_cap,
                        "GdipGetPenDashCap197819" => s.dash_cap,
                        "GdipGetPenLineJoin" => s.join,
                        "GdipGetPenDashStyle" => s.dash_style,
                        "GdipGetPenDashCount" => {
                            if s.dash_style == geom::DASH_CUSTOM {
                                s.dashes.len() as u32
                            } else {
                                geom::dash_pattern(s.dash_style).len() as u32
                            }
                        }
                        "GdipGetPenMode" => s.alignment,
                        "GdipGetPenCompoundCount" => s.compound.len() as u32,
                        _ => match p.brush {
                            Brush::Solid(_) => 0,
                            ref b => b.kind(),
                        },
                    },
                ),
            }
            OK
        }
        "GdipSetPenColor" => edit_pen(ctx, h, |p| {
            p.brush = Brush::Solid(a.u(1));
            true
        }),
        "GdipSetPenWidth" => edit_pen(ctx, h, |p| {
            p.stroke.width = a.f(1);
            true
        }),
        "GdipSetPenUnit" => {
            if a.u(1) == UNIT_DISPLAY {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.unit = a.u(1);
                true
            })
        }
        "GdipSetPenStartCap" | "GdipSetPenEndCap" | "GdipSetPenDashCap197819" | "GdipSetPenLineJoin" | "GdipSetPenMode" => {
            let v = a.u(1);
            edit_pen(ctx, h, |p| {
                match name {
                    "GdipSetPenStartCap" => p.stroke.start_cap = v,
                    "GdipSetPenEndCap" => p.stroke.end_cap = v,
                    "GdipSetPenDashCap197819" => p.stroke.dash_cap = v,
                    "GdipSetPenLineJoin" => p.stroke.join = v,
                    _ => p.stroke.alignment = v,
                }
                true
            })
        }
        // (pen, start, end, dash)
        "GdipSetPenLineCap197819" => edit_pen(ctx, h, |p| {
            p.stroke.start_cap = a.u(1);
            p.stroke.end_cap = a.u(2);
            p.stroke.dash_cap = a.u(3);
            true
        }),
        "GdipSetPenMiterLimit" => edit_pen(ctx, h, |p| {
            p.stroke.miter_limit = a.f(1).max(1.0);
            true
        }),
        "GdipSetPenDashStyle" => {
            if a.u(1) > geom::DASH_CUSTOM {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.dash_style = a.u(1);
                if a.u(1) == geom::DASH_CUSTOM && p.stroke.dashes.is_empty() {
                    p.stroke.dashes = vec![1.0, 1.0];
                }
                true
            })
        }
        "GdipSetPenDashOffset" => edit_pen(ctx, h, |p| {
            p.stroke.dash_offset = a.f(1);
            true
        }),
        // (pen, dashes, count)
        "GdipSetPenDashArray" => {
            let dashes = read_floats(memory, a.u(1), a.u(2));
            if dashes.is_empty() || dashes.iter().any(|&d| !(d > 0.0)) {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.dashes = dashes;
                p.stroke.dash_style = geom::DASH_CUSTOM;
                true
            })
        }
        "GdipGetPenDashArray" | "GdipGetPenCompoundArray" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let values: Vec<f32> = if name == "GdipGetPenCompoundArray" {
                p.stroke.compound
            } else if p.stroke.dash_style == geom::DASH_CUSTOM {
                p.stroke.dashes
            } else {
                geom::dash_pattern(p.stroke.dash_style).to_vec()
            };
            if (a.u(2) as usize) < values.len() {
                return Some(INVALID_PARAMETER);
            }
            for (i, v) in values.iter().enumerate() {
                write_f32(memory, a.u(1) + 4 * i as u32, *v);
            }
            OK
        }
        // (pen, positions, count): pairs of positions across the pen, from 0
        // to 1 and rising, each pair a band.
        "GdipSetPenCompoundArray" => {
            let values = read_floats(memory, a.u(1), a.u(2));
            let rising = values.windows(2).all(|w| w[0] <= w[1]);
            if values.len() < 2 || values.len() % 2 != 0 || !rising || values.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.compound = values;
                true
            })
        }
        "GdipSetPenBrushFill" => match brush_of(ctx, a.u(1)) {
            Some(b) => edit_pen(ctx, h, |p| {
                p.brush = b;
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipGetPenBrushFill" => match pen_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Brush(p.brush));
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipSetPenTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_pen(ctx, h, |p| {
                p.transform = m;
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipGetPenTransform" => match pen_of(ctx, h) {
            Some(p) => edit(ctx, a.u(1), |o| match o {
                Object::Matrix(m) => {
                    *m = p.transform;
                    Some(OK)
                }
                _ => None,
            }),
            None => INVALID_PARAMETER,
        },
        "GdipResetPenTransform" => edit_pen(ctx, h, |p| {
            p.transform = IDENTITY;
            true
        }),
        "GdipMultiplyPenTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_pen(ctx, h, |p| {
                p.transform = p.transform.combine(&m, a.u(2) == 1);
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipTranslatePenTransform" | "GdipScalePenTransform" | "GdipRotatePenTransform" => {
            let (op, order) = match name {
                "GdipTranslatePenTransform" => (Matrix::translate(a.f(1), a.f(2)), a.u(3)),
                "GdipScalePenTransform" => (Matrix::scale(a.f(1), a.f(2)), a.u(3)),
                _ => (Matrix::rotate(a.f(1)), a.u(2)),
            };
            edit_pen(ctx, h, |p| {
                p.transform = p.transform.combine(&op, order == 1);
                true
            })
        }
        // (pen, custom cap): the cap copied; the end becomes LineCapCustom.
        "GdipSetPenCustomStartCap" | "GdipSetPenCustomEndCap" => {
            let Some(Object::LineCap(cap)) = get(ctx, a.u(1)) else { return Some(INVALID_PARAMETER) };
            let start = name == "GdipSetPenCustomStartCap";
            edit_pen(ctx, h, |p| {
                if start {
                    p.stroke.start_cap = geom::CAP_CUSTOM;
                    p.stroke.custom_start = Some(cap);
                } else {
                    p.stroke.end_cap = geom::CAP_CUSTOM;
                    p.stroke.custom_end = Some(cap);
                }
                true
            })
        }
        // (pen, &cap): a copy of it, or NULL when the pen has none.
        "GdipGetPenCustomStartCap" | "GdipGetPenCustomEndCap" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            if a.u(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let cap = if name == "GdipGetPenCustomStartCap" { p.stroke.custom_start } else { p.stroke.custom_end };
            let handle = cap.map_or(0, |c| add(ctx, Object::LineCap(c)));
            let _ = memory.write_ptr(a.u(1), u64::from(handle));
            OK
        }
        _ => return None,
    })
}

// ── Custom line caps ─────────────────────────────────────────────────────

fn edit_cap(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut geom::CustomCap) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::LineCap(c) => change(c).then_some(OK),
        _ => None,
    })
}

pub(super) fn line_caps(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    let new_cap = |memory: &mut dyn GuestMemory, out: u32, c: geom::CustomCap| {
        if out == 0 {
            return INVALID_PARAMETER;
        }
        let handle = add(ctx, Object::LineCap(c));
        write_handle(memory, out, handle)
    };
    let cap = || match get(ctx, h) {
        Some(Object::LineCap(c)) => Some(c),
        _ => None,
    };
    // Base caps and a stroke's caps are the plain ones.
    let plain = |c: u32| c <= geom::CAP_TRIANGLE;
    Some(match name {
        // (fill path, stroke path, base cap, base inset, &cap)
        "GdipCreateCustomLineCap" => {
            let fill = path_of(ctx, a.u(0));
            let stroke = path_of(ctx, a.u(1));
            if fill.is_none() && stroke.is_none() {
                return Some(INVALID_PARAMETER);
            }
            new_cap(memory, a.u(4), geom::CustomCap::new(fill, stroke, a.u(2), a.f(3)))
        }
        // (height, width, filled, &cap)
        "GdipCreateAdjustableArrowCap" => new_cap(memory, a.u(3), geom::CustomCap::arrow(a.f(0), a.f(1), a.u(2) != 0)),
        "GdipDeleteCustomLineCap" => status(matches!(remove(ctx, h), Some(Object::LineCap(_)))),
        "GdipCloneCustomLineCap" => match cap() {
            Some(c) => new_cap(memory, a.u(1), c),
            None => INVALID_PARAMETER,
        },
        "GdipGetCustomLineCapType" | "GdipGetCustomLineCapBaseCap" | "GdipGetCustomLineCapStrokeJoin" | "GdipGetCustomLineCapBaseInset"
        | "GdipGetCustomLineCapWidthScale" | "GdipGetCustomLineCapStrokeCaps" | "GdipGetAdjustableArrowCapHeight"
        | "GdipGetAdjustableArrowCapWidth" | "GdipGetAdjustableArrowCapMiddleInset" | "GdipGetAdjustableArrowCapFillState" => {
            let Some(c) = cap() else { return Some(INVALID_PARAMETER) };
            let out = a.u(1);
            if out == 0 {
                return Some(INVALID_PARAMETER);
            }
            if name.starts_with("GdipGetAdjustableArrowCap") {
                let Some(arrow) = c.arrow else { return Some(INVALID_PARAMETER) };
                match name {
                    "GdipGetAdjustableArrowCapHeight" => write_f32(memory, out, arrow.height),
                    "GdipGetAdjustableArrowCapWidth" => write_f32(memory, out, arrow.width),
                    "GdipGetAdjustableArrowCapMiddleInset" => write_f32(memory, out, arrow.middle_inset),
                    _ => write_u32(memory, out, u32::from(arrow.filled)),
                }
                return Some(OK);
            }
            match name {
                "GdipGetCustomLineCapType" => write_u32(memory, out, c.kind()),
                "GdipGetCustomLineCapBaseCap" => write_u32(memory, out, c.base_cap),
                "GdipGetCustomLineCapStrokeJoin" => write_u32(memory, out, c.stroke_join),
                "GdipGetCustomLineCapBaseInset" => write_f32(memory, out, c.base_inset),
                "GdipGetCustomLineCapWidthScale" => write_f32(memory, out, c.width_scale),
                _ => {
                    write_u32(memory, out, c.stroke_start);
                    write_u32(memory, a.u(2), c.stroke_end);
                }
            }
            OK
        }
        "GdipSetCustomLineCapStrokeCaps" => {
            let (start, end) = (a.u(1), a.u(2));
            if !plain(start) || !plain(end) {
                return Some(INVALID_PARAMETER);
            }
            edit_cap(ctx, h, |c| {
                c.stroke_start = start;
                c.stroke_end = end;
                true
            })
        }
        "GdipSetCustomLineCapBaseCap" => {
            if !plain(a.u(1)) {
                return Some(INVALID_PARAMETER);
            }
            edit_cap(ctx, h, |c| {
                c.base_cap = a.u(1);
                true
            })
        }
        "GdipSetCustomLineCapStrokeJoin" => edit_cap(ctx, h, |c| {
            c.stroke_join = a.u(1);
            true
        }),
        "GdipSetCustomLineCapBaseInset" => edit_cap(ctx, h, |c| {
            c.base_inset = a.f(1);
            true
        }),
        "GdipSetCustomLineCapWidthScale" => edit_cap(ctx, h, |c| {
            c.width_scale = a.f(1);
            true
        }),
        // An arrow's settings make its shape and base inset again.
        "GdipSetAdjustableArrowCapHeight" | "GdipSetAdjustableArrowCapWidth" | "GdipSetAdjustableArrowCapMiddleInset"
        | "GdipSetAdjustableArrowCapFillState" => edit_cap(ctx, h, |c| {
            let Some(arrow) = c.arrow.as_mut() else { return false };
            match name {
                "GdipSetAdjustableArrowCapHeight" => arrow.height = a.f(1),
                "GdipSetAdjustableArrowCapWidth" => arrow.width = a.f(1),
                "GdipSetAdjustableArrowCapMiddleInset" => arrow.middle_inset = a.f(1),
                _ => arrow.filled = a.u(1) != 0,
            }
            c.update_arrow();
            true
        }),
        _ => return None,
    })
}
