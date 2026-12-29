//! Blend factors, and dual-source blending (OpenGL 3.3 section 4.1.7,
//! ARB_blend_func_extended): the `SRC1` factors read the fragment shader's
//! second colour, the output at location 0 with index 1. Alacritty's
//! subpixel text blends each channel by it (#2892).

use crate::win32::opengl::shading::FragmentProgram;
use crate::win32::raster::{Blend, Factor};

/// The factor `glBlendFunc`'s value names.
pub(super) fn gl_factor(f: u32) -> Option<Factor> {
    Some(match f {
        0 => Factor::Zero,
        1 => Factor::One,
        0x0300 => Factor::SrcColor,
        0x0301 => Factor::InvSrcColor,
        0x0302 => Factor::SrcAlpha,
        0x0303 => Factor::InvSrcAlpha,
        0x0304 => Factor::DstAlpha,
        0x0305 => Factor::InvDstAlpha,
        0x0306 => Factor::DstColor,
        0x0307 => Factor::InvDstColor,
        0x0308 => Factor::SrcAlphaSaturate,
        0x8001 => Factor::Constant,
        0x8002 => Factor::InvConstant,
        0x8003 => Factor::ConstantAlpha,
        0x8004 => Factor::InvConstantAlpha,
        0x88F9 => Factor::Src1Color,
        0x88FA => Factor::InvSrc1Color,
        0x8589 => Factor::Src1Alpha,
        0x88FB => Factor::InvSrc1Alpha,
        _ => return None,
    })
}

/// The second source colour of the fragment `program` shaded last, not
/// clamped; `color` when `blend` reads none or there is no program.
#[inline]
pub(in crate::win32::opengl) fn second(blend: &Blend, program: Option<&FragmentProgram>, color: [f32; 4]) -> [f32; 4] {
    match program {
        Some(p) if blend.dual_source() => p.output(1),
        _ => color,
    }
}
