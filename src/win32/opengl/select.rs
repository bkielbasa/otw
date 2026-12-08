//! OpenGL 1.x's other render modes (glRenderMode): selection, which
//! picking in CAD and modelling programs uses, and feedback.
//!
//! In GL_SELECT nothing is drawn: each primitive that reaches the clip
//! volume (after clipping and culling; a valid glRasterPos too) sets the
//! hit flag and widens the hit's depth range, and the next change of the
//! name stack (glInitNames, glPushName, glPopName, glLoadName) or
//! glRenderMode writes a hit record into glSelectBuffer's buffer: the
//! number of names, the minimum and maximum window depth scaled to
//! 0..2^32-1, then the names from the bottom of the stack.
//!
//! In GL_FEEDBACK nothing is drawn either: each primitive, clipped,
//! goes into glFeedbackBuffer's buffer as a token and its vertices in
//! window coordinates (as many values a vertex as the buffer's type
//! says): GL_POINT_TOKEN, GL_LINE_TOKEN or GL_LINE_RESET_TOKEN (the
//! first segment after the line stipple restarts), GL_POLYGON_TOKEN and
//! its vertex count, GL_BITMAP_TOKEN, GL_DRAW_PIXEL_TOKEN,
//! GL_COPY_PIXEL_TOKEN with the raster position, and
//! GL_PASS_THROUGH_TOKEN with glPassThrough's value.
//!
//! The buffers are written into the program's memory when glRenderMode
//! leaves the mode (what it returns: the hit records or values written,
//! -1 when they did not fit); until then their contents are undefined,
//! as the specification has it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use crate::win32::raster::Vertex;

pub const GL_RENDER: u32 = 0x1C00;
pub const GL_FEEDBACK: u32 = 0x1C01;
pub const GL_SELECT: u32 = 0x1C02;

pub const GL_2D: u32 = 0x0600;
pub const GL_3D: u32 = 0x0601;
pub const GL_3D_COLOR: u32 = 0x0602;
pub const GL_3D_COLOR_TEXTURE: u32 = 0x0603;
pub const GL_4D_COLOR_TEXTURE: u32 = 0x0604;

pub const GL_PASS_THROUGH_TOKEN: u32 = 0x0700;
pub const GL_POINT_TOKEN: u32 = 0x0701;
pub const GL_LINE_TOKEN: u32 = 0x0702;
pub const GL_POLYGON_TOKEN: u32 = 0x0703;
pub const GL_BITMAP_TOKEN: u32 = 0x0704;
pub const GL_DRAW_PIXEL_TOKEN: u32 = 0x0705;
pub const GL_COPY_PIXEL_TOKEN: u32 = 0x0706;
pub const GL_LINE_RESET_TOKEN: u32 = 0x0707;

/// GL_MAX_NAME_STACK_DEPTH.
pub const MAX_NAMES: usize = 64;

/// The selection and feedback state of a context.
#[derive(Clone, Debug)]
pub struct Picking {
    /// GL_RENDER, GL_SELECT or GL_FEEDBACK.
    pub mode: u32,
    /// glSelectBuffer: the buffer's address and size in words.
    pub select_at: u32,
    pub select_size: u32,
    /// glFeedbackBuffer: address, size in values and type (GL_2D...).
    pub feedback_at: u32,
    pub feedback_size: u32,
    pub feedback_type: u32,
    pub names: Vec<u32>,
    /// The hit since the last record: its minimum and maximum depth.
    pub hit: Option<(f32, f32)>,
    /// The select buffer's words (as many as fit) and how many were
    /// written in all, and the hit records.
    pub records: Vec<u32>,
    pub written: usize,
    pub hits: u32,
    /// The feedback buffer's values (as many as fit) and how many were
    /// written in all.
    pub feedback: Vec<f32>,
}

impl Default for Picking {
    fn default() -> Self {
        Picking {
            mode: GL_RENDER,
            select_at: 0,
            select_size: 0,
            feedback_at: 0,
            feedback_size: 0,
            feedback_type: GL_2D,
            names: Vec::new(),
            hit: None,
            records: Vec::new(),
            written: 0,
            hits: 0,
            feedback: Vec::new(),
        }
    }
}

/// What glRenderMode hands back: its value, and the words to write into
/// the program's buffer (its address and bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct Leave {
    pub value: i32,
    pub write: Option<(u32, Vec<u8>)>,
}

impl Picking {
    /// A selection hit at window depth `z`.
    pub fn hit_at(&mut self, z: f32) {
        let (lo, hi) = self.hit.unwrap_or((1.0, 0.0));
        self.hit = Some((lo.min(z), hi.max(z)));
    }

    fn word(&mut self, value: u32) {
        if self.records.len() < self.select_size as usize {
            self.records.push(value);
        }
        self.written += 1;
    }

    /// Write the hit record of the hit there is (if any).
    pub fn flush_hit(&mut self) {
        let Some((lo, hi)) = self.hit.take() else { return };
        let scale = |z: f32| (f64::from(z.clamp(0.0, 1.0)) * 4_294_967_295.0) as u32;
        self.word(self.names.len() as u32);
        self.word(scale(lo));
        self.word(scale(hi));
        for i in 0..self.names.len() {
            self.word(self.names[i]);
        }
        self.hits += 1;
    }

    /// A value into the feedback buffer.
    pub fn value(&mut self, v: f32) {
        if self.feedback.len() < self.feedback_size as usize {
            self.feedback.push(v);
        }
        self.written += 1;
    }

    pub fn token(&mut self, token: u32) {
        self.value(token as f32);
    }

    /// A vertex into the feedback buffer, as many values as its type
    /// takes: window x, y, z, clip w, colour and texture coordinates.
    pub fn vertex(&mut self, v: &Feedback) {
        let t = self.feedback_type;
        self.value(v.window[0]);
        self.value(v.window[1]);
        if t != GL_2D {
            self.value(v.window[2]);
        }
        if t == GL_4D_COLOR_TEXTURE {
            self.value(v.window[3]);
        }
        if matches!(t, GL_3D_COLOR | GL_3D_COLOR_TEXTURE | GL_4D_COLOR_TEXTURE) {
            for c in v.color {
                self.value(c);
            }
        }
        if matches!(t, GL_3D_COLOR_TEXTURE | GL_4D_COLOR_TEXTURE) {
            for c in v.texcoord {
                self.value(c);
            }
        }
    }

    /// Leave the mode for `mode` (already checked): what glRenderMode
    /// returns and writes.
    pub fn leave(&mut self) -> Leave {
        let leave = match self.mode {
            GL_SELECT => {
                self.flush_hit();
                let bytes: Vec<u8> = self.records.iter().flat_map(|w| w.to_le_bytes()).collect();
                let value = if self.written > self.select_size as usize { -1 } else { self.hits as i32 };
                Leave { value, write: Some((self.select_at, bytes)) }
            }
            GL_FEEDBACK => {
                let bytes: Vec<u8> = self.feedback.iter().flat_map(|v| v.to_le_bytes()).collect();
                let value = if self.written > self.feedback_size as usize { -1 } else { self.written as i32 };
                Leave { value, write: Some((self.feedback_at, bytes)) }
            }
            _ => Leave { value: 0, write: None },
        };
        self.records.clear();
        self.feedback.clear();
        self.written = 0;
        self.hits = 0;
        self.hit = None;
        self.names.clear();
        leave
    }
}

/// A vertex as feedback gives it: window x, y, z and clip w, colour and
/// unit 0's texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feedback {
    pub window: [f32; 4],
    pub color: [f32; 4],
    pub texcoord: [f32; 4],
}

/// A vertex being clipped: clip position, colour, texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipVertex {
    pub clip: [f32; 4],
    pub color: [f32; 4],
    pub texcoord: [f32; 4],
}

impl ClipVertex {
    fn lerp(&self, other: &ClipVertex, t: f32) -> ClipVertex {
        let mix = |a: [f32; 4], b: [f32; 4]| core::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        ClipVertex { clip: mix(self.clip, other.clip), color: mix(self.color, other.color), texcoord: mix(self.texcoord, other.texcoord) }
    }

    /// Its distance inside clip plane `plane` (-w <= x, y, z <= w).
    fn distance(&self, plane: usize) -> f32 {
        let [x, y, z, w] = self.clip;
        match plane {
            0 => w + x,
            1 => w - x,
            2 => w + y,
            3 => w - y,
            4 => w + z,
            _ => w - z,
        }
    }

    pub fn inside(&self) -> bool {
        (0..6).all(|p| self.distance(p) >= 0.0)
    }
}

/// A polygon clipped to the clip volume (Sutherland-Hodgman, one plane
/// after another).
pub fn clip_polygon(polygon: &[ClipVertex]) -> Vec<ClipVertex> {
    let mut out = polygon.to_vec();
    for plane in 0..6 {
        if out.is_empty() {
            break;
        }
        let input = core::mem::take(&mut out);
        for i in 0..input.len() {
            let a = &input[i];
            let b = &input[(i + 1) % input.len()];
            let (da, db) = (a.distance(plane), b.distance(plane));
            if da >= 0.0 {
                out.push(*a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                out.push(a.lerp(b, da / (da - db)));
            }
        }
    }
    out
}

/// A line clipped to the clip volume; None when none of it is inside.
pub fn clip_line(a: &ClipVertex, b: &ClipVertex) -> Option<(ClipVertex, ClipVertex)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for plane in 0..6 {
        let (da, db) = (a.distance(plane), b.distance(plane));
        if da < 0.0 && db < 0.0 {
            return None;
        }
        if da < 0.0 {
            t0 = t0.max(da / (da - db));
        } else if db < 0.0 {
            t1 = t1.min(da / (da - db));
        }
    }
    (t0 <= t1).then(|| (a.lerp(b, t0), a.lerp(b, t1)))
}

/// The polygons, lines and points of `mode`'s `n` vertices, by index:
/// polygons whole (a quad stays four vertices), lines with whether the
/// stipple restarts at them.
pub struct Primitives {
    pub points: Vec<usize>,
    pub lines: Vec<(usize, usize, bool)>,
    pub polygons: Vec<Vec<usize>>,
}

pub fn primitives(mode: u32, n: usize) -> Primitives {
    let mut p = Primitives { points: Vec::new(), lines: Vec::new(), polygons: Vec::new() };
    match mode {
        GL_POINTS => p.points.extend(0..n),
        GL_LINES => p.lines.extend((0..n / 2).map(|i| (2 * i, 2 * i + 1, true))),
        GL_LINE_STRIP | GL_LINE_LOOP => {
            p.lines.extend((1..n).map(|i| (i - 1, i, i == 1)));
            if mode == GL_LINE_LOOP && n > 1 {
                p.lines.push((n - 1, 0, n == 2));
            }
        }
        GL_TRIANGLES => p.polygons.extend((0..n / 3).map(|i| vec![3 * i, 3 * i + 1, 3 * i + 2])),
        GL_TRIANGLE_STRIP => {
            for i in 2..n {
                p.polygons.push(if i % 2 == 0 { vec![i - 2, i - 1, i] } else { vec![i - 1, i - 2, i] });
            }
        }
        GL_TRIANGLE_FAN => p.polygons.extend((2..n).map(|i| vec![0, i - 1, i])),
        GL_QUADS => p.polygons.extend((0..n / 4).map(|q| (4 * q..4 * q + 4).collect())),
        GL_QUAD_STRIP => p.polygons.extend((0..n.saturating_sub(2) / 2).map(|q| vec![2 * q, 2 * q + 1, 2 * q + 3, 2 * q + 2])),
        GL_POLYGON if n >= 3 => p.polygons.push((0..n).collect()),
        _ => {}
    }
    p
}

impl Context {
    /// Window coordinates (x, y, depth and clip w) of a clip position.
    pub fn window_of(&self, clip: [f32; 4]) -> [f32; 4] {
        let w = clip[3];
        let inv = if w != 0.0 { 1.0 / w } else { 0.0 };
        let [vx, vy, vw, vh] = self.viewport;
        let (n, f) = self.depth_range;
        [
            vx as f32 + (clip[0] * inv + 1.0) * 0.5 * vw as f32,
            vy as f32 + (clip[1] * inv + 1.0) * 0.5 * vh as f32,
            n + (clip[2] * inv + 1.0) * 0.5 * (f - n),
            w,
        ]
    }

    fn feedback_of(&self, v: &ClipVertex) -> Feedback {
        Feedback { window: self.window_of(v.clip), color: v.color, texcoord: v.texcoord }
    }

    /// Whether the selection or feedback mode takes draws instead of the
    /// framebuffer.
    pub fn picking(&self) -> bool {
        self.picking.mode != GL_RENDER
    }

    /// A draw in GL_SELECT or GL_FEEDBACK: its primitives clipped,
    /// culled and recorded (`fixed`: the vertex values are the fixed
    /// function's, colour then texture coordinates).
    pub fn pick(&mut self, mode: u32, transformed: &[Vertex], fixed: bool) {
        let current = self.current;
        let vertices: Vec<ClipVertex> = transformed
            .iter()
            .map(|v| {
                let at = |i: usize, or: [f32; 4]| -> [f32; 4] {
                    if fixed && v.values.len() >= i + 4 {
                        core::array::from_fn(|k| v.values[i + k])
                    } else {
                        or
                    }
                };
                ClipVertex { clip: v.position, color: at(0, current.color), texcoord: at(4, current.texcoord) }
            })
            .collect();
        let prims = primitives(mode, vertices.len());
        let select = self.picking.mode == GL_SELECT;
        for &i in &prims.points {
            let v = vertices[i];
            if !v.inside() {
                continue;
            }
            let fb = self.feedback_of(&v);
            if select {
                self.picking.hit_at(fb.window[2]);
            } else {
                self.picking.token(GL_POINT_TOKEN);
                self.picking.vertex(&fb);
            }
        }
        for &(a, b, reset) in &prims.lines {
            self.pick_line(&vertices[a], &vertices[b], reset);
        }
        for polygon in &prims.polygons {
            let corners: Vec<ClipVertex> = polygon.iter().map(|&i| vertices[i]).collect();
            self.pick_polygon(&corners);
        }
    }

    fn pick_line(&mut self, a: &ClipVertex, b: &ClipVertex, reset: bool) {
        let Some((a, b)) = clip_line(a, b) else { return };
        let (fa, fb) = (self.feedback_of(&a), self.feedback_of(&b));
        if self.picking.mode == GL_SELECT {
            self.picking.hit_at(fa.window[2]);
            self.picking.hit_at(fb.window[2]);
        } else {
            self.picking.token(if reset { GL_LINE_RESET_TOKEN } else { GL_LINE_TOKEN });
            self.picking.vertex(&fa);
            self.picking.vertex(&fb);
        }
    }

    fn pick_polygon(&mut self, corners: &[ClipVertex]) {
        let clipped = clip_polygon(corners);
        if clipped.len() < 3 {
            return;
        }
        let windowed: Vec<Feedback> = clipped.iter().map(|v| self.feedback_of(v)).collect();
        // Its facing by its area in window coordinates.
        let area: f32 = (0..windowed.len())
            .map(|i| {
                let (p, q) = (windowed[i].window, windowed[(i + 1) % windowed.len()].window);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        let front = (area > 0.0) == (self.front_face != GL_CW);
        if self.is_enabled(GL_CULL_FACE) {
            let culled = match self.cull_mode {
                GL_FRONT => front,
                GL_FRONT_AND_BACK => true,
                _ => !front,
            };
            if culled {
                return;
            }
        }
        let polygon_mode = self.polygon_mode[usize::from(!front)];
        match polygon_mode {
            GL_POINT => {
                for v in &windowed {
                    if self.picking.mode == GL_SELECT {
                        self.picking.hit_at(v.window[2]);
                    } else {
                        self.picking.token(GL_POINT_TOKEN);
                        self.picking.vertex(v);
                    }
                }
            }
            GL_LINE => {
                for i in 0..windowed.len() {
                    let (a, b) = (&windowed[i], &windowed[(i + 1) % windowed.len()]);
                    if self.picking.mode == GL_SELECT {
                        self.picking.hit_at(a.window[2]);
                        self.picking.hit_at(b.window[2]);
                    } else {
                        self.picking.token(if i == 0 { GL_LINE_RESET_TOKEN } else { GL_LINE_TOKEN });
                        self.picking.vertex(a);
                        self.picking.vertex(b);
                    }
                }
            }
            _ => {
                if self.picking.mode == GL_SELECT {
                    for v in &windowed {
                        self.picking.hit_at(v.window[2]);
                    }
                } else {
                    self.picking.token(GL_POLYGON_TOKEN);
                    self.picking.value(windowed.len() as f32);
                    for v in &windowed {
                        self.picking.vertex(v);
                    }
                }
            }
        }
    }

    /// The raster position as a feedback vertex, when it is valid.
    fn raster_feedback(&self) -> Option<Feedback> {
        let ([x, y, z], color) = self.raster_pos?;
        let (texcoord, w) = self.raster_extra;
        Some(Feedback { window: [x, y, z, w], color, texcoord })
    }

    /// glBitmap, glDrawPixels or glCopyPixels in feedback mode: their
    /// token and the raster position, when it is valid.
    pub fn pixel_feedback(&mut self, token: u32) {
        if self.picking.mode != GL_FEEDBACK {
            return;
        }
        if let Some(v) = self.raster_feedback() {
            self.picking.token(token);
            self.picking.vertex(&v);
        }
    }

    /// glPassThrough.
    pub fn pass_through(&mut self, value: f32) {
        if self.picking.mode == GL_FEEDBACK {
            self.picking.token(GL_PASS_THROUGH_TOKEN);
            self.picking.value(value);
        }
    }

    /// The name stack's commands: glInitNames (None, false),
    /// glPushName (Some, true), glPopName (None, true), glLoadName
    /// (Some, false). Only selection mode has a name stack.
    pub fn name_stack(&mut self, name: Option<u32>, push_or_pop: bool) {
        if self.picking.mode != GL_SELECT {
            return;
        }
        match (name, push_or_pop) {
            (None, false) => {
                self.picking.flush_hit();
                self.picking.names.clear();
            }
            (Some(n), true) => {
                self.picking.flush_hit();
                if self.picking.names.len() >= MAX_NAMES {
                    self.set_error(GL_STACK_OVERFLOW);
                } else {
                    self.picking.names.push(n);
                }
            }
            (None, true) => {
                self.picking.flush_hit();
                if self.picking.names.pop().is_none() {
                    self.set_error(GL_STACK_UNDERFLOW);
                }
            }
            (Some(n), false) => {
                if self.picking.names.is_empty() {
                    return self.set_error(GL_INVALID_OPERATION);
                }
                self.picking.flush_hit();
                if let Some(top) = self.picking.names.last_mut() {
                    *top = n;
                }
            }
        }
    }

    /// glSelectBuffer.
    pub fn select_buffer(&mut self, size: i32, at: u32) {
        if self.picking.mode == GL_SELECT {
            return self.set_error(GL_INVALID_OPERATION);
        }
        if size < 0 {
            return self.set_error(GL_INVALID_VALUE);
        }
        self.picking.select_at = at;
        self.picking.select_size = size as u32;
    }

    /// glFeedbackBuffer.
    pub fn feedback_buffer(&mut self, size: i32, kind: u32, at: u32) {
        if self.picking.mode == GL_FEEDBACK {
            return self.set_error(GL_INVALID_OPERATION);
        }
        if !(GL_2D..=GL_4D_COLOR_TEXTURE).contains(&kind) {
            return self.set_error(GL_INVALID_ENUM);
        }
        if size < 0 {
            return self.set_error(GL_INVALID_VALUE);
        }
        self.picking.feedback_at = at;
        self.picking.feedback_size = size as u32;
        self.picking.feedback_type = kind;
    }

    /// glRenderMode: what leaving the mode returns and writes.
    pub fn render_mode(&mut self, mode: u32) -> Leave {
        let none = Leave { value: 0, write: None };
        if self.primitive.is_some() {
            self.set_error(GL_INVALID_OPERATION);
            return none;
        }
        if !(GL_RENDER..=GL_SELECT).contains(&mode) {
            self.set_error(GL_INVALID_ENUM);
            return none;
        }
        if (mode == GL_SELECT && self.picking.select_size == 0) || (mode == GL_FEEDBACK && self.picking.feedback_size == 0) {
            self.set_error(GL_INVALID_OPERATION);
            return none;
        }
        let leave = self.picking.leave();
        self.picking.mode = mode;
        leave
    }
}
