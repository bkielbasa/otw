//! Matrices.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Matrices ─────────────────────────────────────────────────────────────

fn edit_matrix(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Matrix) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Matrix(m) => change(m).then_some(OK),
        _ => None,
    })
}

pub(super) fn matrices(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    let new_matrix = |memory: &mut dyn GuestMemory, out: u32, m: Matrix| {
        let handle = add(ctx, Object::Matrix(m));
        write_handle(memory, out, handle)
    };
    Some(match name {
        "GdipCreateMatrix" => new_matrix(memory, a.u(0), IDENTITY),
        "GdipCreateMatrix2" => new_matrix(memory, a.u(6), Matrix([a.f(0), a.f(1), a.f(2), a.f(3), a.f(4), a.f(5)])),
        // (rect, points[3], &matrix): the rectangle onto the parallelogram.
        "GdipCreateMatrix3" | "GdipCreateMatrix3I" => {
            let r = read_rect(memory, a.u(0), int);
            let p = read_points(memory, a.u(1), 3, int);
            if r.w == 0.0 || r.h == 0.0 || p.len() < 3 {
                return Some(INVALID_PARAMETER);
            }
            let (m11, m12) = ((p[1].0 - p[0].0) / r.w, (p[1].1 - p[0].1) / r.w);
            let (m21, m22) = ((p[2].0 - p[0].0) / r.h, (p[2].1 - p[0].1) / r.h);
            let m = Matrix([m11, m12, m21, m22, p[0].0 - r.x * m11 - r.y * m21, p[0].1 - r.x * m12 - r.y * m22]);
            new_matrix(memory, a.u(2), m)
        }
        "GdipCloneMatrix" => match matrix_of(ctx, h) {
            Some(m) => new_matrix(memory, a.u(1), m),
            None => INVALID_PARAMETER,
        },
        "GdipDeleteMatrix" => status(matches!(remove(ctx, h), Some(Object::Matrix(_)))),
        "GdipSetMatrixElements" => edit_matrix(ctx, h, |m| {
            *m = Matrix([a.f(1), a.f(2), a.f(3), a.f(4), a.f(5), a.f(6)]);
            true
        }),
        "GdipGetMatrixElements" => match matrix_of(ctx, h) {
            Some(m) => {
                for (i, v) in m.0.iter().enumerate() {
                    write_f32(memory, a.u(1) + 4 * i as u32, *v);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipMultiplyMatrix" => match matrix_of(ctx, a.u(1)) {
            Some(other) => edit_matrix(ctx, h, |m| {
                *m = m.combine(&other, a.u(2) == 1);
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateMatrix" | "GdipScaleMatrix" | "GdipShearMatrix" => {
            let op = match name {
                "GdipTranslateMatrix" => Matrix::translate(a.f(1), a.f(2)),
                "GdipScaleMatrix" => Matrix::scale(a.f(1), a.f(2)),
                _ => Matrix::shear(a.f(1), a.f(2)),
            };
            edit_matrix(ctx, h, |m| {
                *m = m.combine(&op, a.u(3) == 1);
                true
            })
        }
        "GdipRotateMatrix" => edit_matrix(ctx, h, |m| {
            *m = m.combine(&Matrix::rotate(a.f(1)), a.u(2) == 1);
            true
        }),
        "GdipInvertMatrix" => edit_matrix(ctx, h, |m| match m.invert() {
            Some(inv) => {
                *m = inv;
                true
            }
            None => false,
        }),
        "GdipTransformMatrixPoints" | "GdipTransformMatrixPointsI" | "GdipVectorTransformMatrixPoints" | "GdipVectorTransformMatrixPointsI" => {
            let Some(m) = matrix_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let vector = name.contains("Vector");
            let points: Vec<Pt> = read_points(memory, a.u(1), a.u(2), int).into_iter().map(|p| if vector { m.apply_vector(p) } else { m.apply(p) }).collect();
            write_points(memory, a.u(1), &points, int);
            OK
        }
        "GdipIsMatrixIdentity" | "GdipIsMatrixInvertible" => match matrix_of(ctx, h) {
            Some(m) => put_bool(memory, a.u(1), if name == "GdipIsMatrixIdentity" { m.is_identity() } else { m.invert().is_some() }),
            None => INVALID_PARAMETER,
        },
        "GdipIsMatrixEqual" => match (matrix_of(ctx, h), matrix_of(ctx, a.u(1))) {
            (Some(x), Some(y)) => put_bool(memory, a.u(2), x == y),
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}
