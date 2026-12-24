//! The flat API's functions, group by group.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{fonts, gdi};
use geom::{RectF, CLOSE};
use image::{Bitmap, Lock};
use paint::{Linear, PathGradient};

mod brushes;
mod drawing;
mod fonts_api;
mod formats;
mod graphics;
mod images;
mod matrices;
mod paths;
mod pens;
mod regions;
mod startup;
pub use self::startup::Session;
pub use self::{fonts_api::*, images::*};
use self::{brushes::*, drawing::*, formats::*, graphics::*, matrices::*, paths::*, pens::*, regions::*, startup::startup};

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> u32 {
    let int = name.ends_with('I');
    startup(ctx, memory, name, a)
        .or_else(|| images(ctx, memory, name, a, int))
        .or_else(|| draw_images(ctx, memory, name, a, int))
        .or_else(|| graphics(ctx, memory, name, a, int))
        .or_else(|| drawing(ctx, memory, name, a, int))
        .or_else(|| strings(ctx, memory, name, a))
        .or_else(|| brushes(ctx, memory, name, a, int))
        .or_else(|| pens(ctx, memory, name, a))
        .or_else(|| line_caps(ctx, memory, name, a))
        .or_else(|| paths(ctx, memory, name, a, int))
        .or_else(|| regions(ctx, memory, name, a, int))
        .or_else(|| matrices(ctx, memory, name, a, int))
        .or_else(|| fonts_api(ctx, memory, name, a))
        .or_else(|| formats(ctx, memory, name, a))
        .unwrap_or(NOT_IMPLEMENTED)
}

fn status(ok: bool) -> u32 {
    if ok {
        OK
    } else {
        INVALID_PARAMETER
    }
}

fn graphics_of(ctx: &ApiContext, handle: u32) -> Option<Graphics> {
    match get(ctx, handle)? {
        Object::Graphics(g) => Some(g),
        _ => None,
    }
}

fn brush_of(ctx: &ApiContext, handle: u32) -> Option<Brush> {
    match get(ctx, handle)? {
        Object::Brush(b) => Some(b),
        _ => None,
    }
}

fn pen_of(ctx: &ApiContext, handle: u32) -> Option<Pen> {
    match get(ctx, handle)? {
        Object::Pen(p) => Some(p),
        _ => None,
    }
}

fn path_of(ctx: &ApiContext, handle: u32) -> Option<Path> {
    match get(ctx, handle)? {
        Object::Path(p) => Some(p),
        _ => None,
    }
}

fn region_of(ctx: &ApiContext, handle: u32) -> Option<Region> {
    match get(ctx, handle)? {
        Object::Region(r) => Some(r),
        _ => None,
    }
}

fn matrix_of(ctx: &ApiContext, handle: u32) -> Option<Matrix> {
    match get(ctx, handle)? {
        Object::Matrix(m) => Some(m),
        _ => None,
    }
}

fn format_of(ctx: &ApiContext, handle: u32) -> StringFormat {
    match get(ctx, handle) {
        Some(Object::Format(f)) => f,
        _ => StringFormat::default(),
    }
}

fn edit_graphics(ctx: &ApiContext, handle: u32, change: impl FnOnce(&mut Graphics)) -> u32 {
    edit(ctx, handle, |o| match o {
        Object::Graphics(g) => {
            change(g);
            Some(OK)
        }
        _ => None,
    })
}

fn put_bool(memory: &mut dyn GuestMemory, va: u64, value: bool) -> u32 {
    if va == 0 {
        return INVALID_PARAMETER;
    }
    write_u32(memory, va, u32::from(value));
    OK
}
