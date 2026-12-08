//! Framebuffer objects: while one is bound for drawing, the context's
//! colour and depth buffers are its attachments' (a texture's level 0 or
//! a renderbuffer, turned top-down as the context keeps pictures), and
//! the window's wait aside; unbinding writes them back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    context::*,
    objects::{is_depth_format, Attachment},
};

pub const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub const GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT: u32 = 0x8CD6;
pub const GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT: u32 = 0x8CD7;

/// A framebuffer object's colour attachment past the first while it is
/// bound: its colour (top row first, as the context's) and floats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtraBuffer {
    pub attachment: usize,
    pub color: Vec<u32>,
    pub floats: Option<Vec<[f32; 4]>>,
}

/// The samples past the first of a bound multisample framebuffer
/// object (the context's `color` and `depth` are sample 0): each a
/// buffer as the context's, top row first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SampleBuffers {
    /// Samples a pixel.
    pub count: u32,
    pub color: Vec<Vec<u32>>,
    pub depth: Vec<Vec<f32>>,
}

/// The average of samples' colours (a resolve); a missing one counts as
/// transparent black.
fn average(samples: impl Iterator<Item = Option<u32>>) -> [f32; 4] {
    let (mut sum, mut n) = ([0.0f32; 4], 0.0f32);
    for s in samples {
        let c = crate::win32::raster::unpack_argb(s.unwrap_or(0));
        for i in 0..4 {
            sum[i] += c[i];
        }
        n += 1.0;
    }
    sum.map(|v| v / n.max(1.0))
}

/// Rows turned over (bottom-first and top-first are each other's flips).
pub fn flip<T: Copy>(data: &[T], width: u32, height: u32) -> Vec<T> {
    let mut out = Vec::with_capacity(data.len());
    for row in (0..height).rev() {
        let at = (row * width) as usize;
        out.extend_from_slice(&data[at..at + width as usize]);
    }
    out
}

impl Context {
    /// An attachment's size.
    fn attachment_size(&self, a: Attachment) -> Option<(u32, u32)> {
        match a {
            Attachment::Layer(name, level, _) => {
                let t = self.textures.get(&name)?;
                let (w, h, _) = t.level(level as usize);
                Some((w, h)).filter(|(w, h)| *w > 0 && *h > 0)
            }
            Attachment::Texture(name, level) => {
                let t = self.textures.get(&name)?;
                let (w, h, _) = t.level(level as usize);
                Some((w, h)).filter(|(w, h)| *w > 0 && *h > 0)
            }
            Attachment::Renderbuffer(name) => {
                let r = self.objects.renderbuffers.get(&name)?;
                Some((r.width, r.height)).filter(|(w, h)| *w > 0 && *h > 0)
            }
            Attachment::None => None,
        }
    }

    /// glCheckFramebufferStatus of a framebuffer object.
    pub fn framebuffer_status(&self, name: u32) -> u32 {
        if name == 0 {
            return GL_FRAMEBUFFER_COMPLETE;
        }
        let Some(fb) = self.objects.framebuffers.get(&name) else { return GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT };
        let attachments: Vec<Attachment> = fb.color.iter().copied().chain([fb.depth, fb.stencil]).filter(|a| *a != Attachment::None).collect();
        if attachments.is_empty() {
            return GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
        }
        if attachments.iter().any(|a| self.attachment_size(*a).is_none()) {
            return GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT;
        }
        GL_FRAMEBUFFER_COMPLETE
    }

    /// An attachment's colour, top row first, and its floats when it
    /// keeps them (a float texture's).
    fn read_attachment(&self, a: Attachment, w: u32, h: u32) -> (Vec<u32>, Option<Vec<[f32; 4]>>) {
        let blank = || vec![0; (w * h) as usize];
        if let Some((t, level, layer)) = a.texture() {
            let Some(texture) = self.textures.get(&t) else { return (blank(), None) };
            let (tw, th, texels) = texture.slice(level as usize, layer);
            if (tw, th) != (w, h) || texels.len() != (w * h) as usize {
                return (blank(), None);
            }
            let floats = texture.slice_floats(level as usize, layer).map(|f| flip(&f, w, h));
            return (flip(texels, w, h), floats);
        }
        match a {
            Attachment::Renderbuffer(r) => match self.objects.renderbuffers.get(&r) {
                Some(rb) if rb.color.len() == (w * h) as usize => (rb.color.clone(), None),
                _ => (blank(), None),
            },
            _ => (blank(), None),
        }
    }

    /// Write colour drawn (top row first) back to an attachment.
    fn write_attachment(&mut self, a: Attachment, color: &[u32], floats: Option<&[[f32; 4]]>, w: u32, h: u32) {
        if let Some((t, level, layer)) = a.texture() {
            let pixels = flip(color, w, h);
            let floats = floats.map(|f| flip(f, w, h));
            if let Some(texture) = self.textures.get_mut(&t) {
                texture.write_slice(level as usize, layer, pixels, floats);
            }
            return;
        }
        if let Attachment::Renderbuffer(r) = a {
            if let Some(rb) = self.objects.renderbuffers.get_mut(&r).filter(|rb| !rb.is_depth()) {
                if rb.color.len() == color.len() {
                    rb.color.copy_from_slice(color);
                }
            }
        }
    }

    /// Write the colour and depth drawn into the bound framebuffer object
    /// back to its attachments.
    pub fn store_framebuffer(&mut self) {
        let name = self.draw_framebuffer;
        let Some(fb) = self.objects.framebuffers.get(&name).cloned() else { return };
        let (w, h) = (self.width, self.height);
        let color = core::mem::take(&mut self.color);
        let floats = self.color_floats.clone();
        self.write_attachment(fb.color[0], &color, floats.as_deref(), w, h);
        self.color = color;
        if let Some(samples) = self.sample_buffers.take() {
            self.write_sample_planes(fb.color[0], fb.depth, &samples, w, h);
            self.sample_buffers = Some(samples);
        }
        for extra in core::mem::take(&mut self.extra_color) {
            if let Some(&a) = fb.color.get(extra.attachment) {
                self.write_attachment(a, &extra.color, extra.floats.as_deref(), w, h);
            }
            self.extra_color.push(extra);
        }
        match fb.depth {
            Attachment::Texture(t, 0) => {
                let values = flip(&self.depth, w, h);
                if let Some(texture) = self.textures.get_mut(&t).filter(|t| t.width == w && t.height == h) {
                    // A depth texture: its values, and grey texels.
                    texture.texels = values.iter().map(|d| crate::win32::raster::pack_argb([*d, *d, *d, 1.0])).collect();
                    texture.depth = Some(values);
                }
            }
            Attachment::Renderbuffer(r) => {
                if let Some(rb) = self.objects.renderbuffers.get_mut(&r) {
                    if rb.depth.len() == self.depth.len() {
                        rb.depth.copy_from_slice(&self.depth);
                    }
                }
            }
            _ => {}
        }
        if let Attachment::Renderbuffer(r) = fb.stencil {
            if let Some(rb) = self.objects.renderbuffers.get_mut(&r) {
                if rb.stencil.len() == self.stencil.len() {
                    rb.stencil.copy_from_slice(&self.stencil);
                }
            }
        }
    }

    /// An attachment's samples a pixel (1: not a multisample one).
    pub fn attachment_samples(&self, a: Attachment) -> u32 {
        match a {
            Attachment::Texture(t, _) | Attachment::Layer(t, _, _) => self.textures.get(&t).map_or(1, |t| t.samples.max(1)),
            Attachment::Renderbuffer(r) => self.objects.renderbuffers.get(&r).map_or(1, |r| r.samples.max(1)),
            Attachment::None => 1,
        }
    }

    /// The samples past the first of a framebuffer object's colour
    /// attachment 0 and depth attachment (as the context keeps them),
    /// when either is multisample; a sample an attachment does not keep
    /// is sample 0's.
    fn read_sample_planes(&self, color: Attachment, depth: Attachment, w: u32, h: u32) -> Option<Box<SampleBuffers>> {
        let count = self.attachment_samples(color).max(self.attachment_samples(depth));
        if count <= 1 {
            return None;
        }
        let n = (w * h) as usize;
        let color_planes = (1..count).map(|k| self.color_sample(color, k, w, h).unwrap_or_else(|| self.color.clone())).collect();
        let depth_planes = (1..count)
            .map(|k| match depth {
                Attachment::Renderbuffer(r) => self.objects.renderbuffers.get(&r).and_then(|rb| rb.sample_depth.get((k as usize - 1) * n..k as usize * n)).map(<[f32]>::to_vec),
                _ => None,
            })
            .map(|plane| plane.unwrap_or_else(|| self.depth.clone()))
            .collect();
        Some(Box::new(SampleBuffers { count, color: color_planes, depth: depth_planes }))
    }

    /// Sample `k` (from 1) of a multisample colour attachment, top row
    /// first.
    fn color_sample(&self, a: Attachment, k: u32, w: u32, h: u32) -> Option<Vec<u32>> {
        let n = (w * h) as usize;
        if let Some((t, level, layer)) = a.texture() {
            let texture = self.textures.get(&t)?;
            if level != 0 || texture.samples <= 1 || (texture.width, texture.height) != (w, h) {
                return None;
            }
            let start = (k as usize - 1) * texture.texels.len() + layer as usize * n;
            return Some(flip(texture.sample_texels.get(start..start + n)?, w, h));
        }
        match a {
            Attachment::Renderbuffer(r) => self.objects.renderbuffers.get(&r)?.sample_color.get((k as usize - 1) * n..k as usize * n).map(<[u32]>::to_vec),
            _ => None,
        }
    }

    /// Write the samples past the first back to the attachments that
    /// keep them.
    fn write_sample_planes(&mut self, color: Attachment, depth: Attachment, samples: &SampleBuffers, w: u32, h: u32) {
        let n = (w * h) as usize;
        for (i, plane) in samples.color.iter().enumerate() {
            if plane.len() != n {
                continue;
            }
            if let Some((t, 0, layer)) = color.texture() {
                if let Some(texture) = self.textures.get_mut(&t).filter(|t| t.samples > 1 && (t.width, t.height) == (w, h)) {
                    let start = i * texture.texels.len() + layer as usize * n;
                    if let Some(slot) = texture.sample_texels.get_mut(start..start + n) {
                        slot.copy_from_slice(&flip(plane, w, h));
                    }
                }
            } else if let Attachment::Renderbuffer(r) = color {
                if let Some(slot) = self.objects.renderbuffers.get_mut(&r).and_then(|rb| rb.sample_color.get_mut(i * n..(i + 1) * n)) {
                    slot.copy_from_slice(plane);
                }
            }
        }
        if let Attachment::Renderbuffer(r) = depth {
            for (i, plane) in samples.depth.iter().enumerate() {
                if let Some(slot) = self.objects.renderbuffers.get_mut(&r).and_then(|rb| rb.sample_depth.get_mut(i * n..(i + 1) * n)) {
                    if plane.len() == n {
                        slot.copy_from_slice(plane);
                    }
                }
            }
        }
    }

    /// Make the context's buffers the bound framebuffer object's.
    fn load_framebuffer(&mut self) {
        let name = self.draw_framebuffer;
        let Some(fb) = self.objects.framebuffers.get(&name).cloned() else { return };
        let size = fb.color.iter().chain([&fb.depth, &fb.stencil]).find_map(|a| self.attachment_size(*a));
        let (w, h) = size.unwrap_or((1, 1));
        self.width = w;
        self.height = h;
        let (color, floats) = self.read_attachment(fb.color[0], w, h);
        self.color = color;
        self.color_floats = floats;
        self.extra_color = (1..fb.color.len())
            .filter(|&i| fb.color[i] != Attachment::None)
            .map(|i| {
                let (color, floats) = self.read_attachment(fb.color[i], w, h);
                ExtraBuffer { attachment: i, color, floats }
            })
            .collect();
        self.depth = match fb.depth {
            Attachment::Texture(t, 0) => match self.textures.get(&t).and_then(|t| t.depth.clone()) {
                Some(d) if d.len() == (w * h) as usize => flip(&d, w, h),
                _ => vec![1.0; (w * h) as usize],
            },
            Attachment::Renderbuffer(r) => match self.objects.renderbuffers.get(&r) {
                Some(rb) if rb.depth.len() == (w * h) as usize => rb.depth.clone(),
                _ => vec![1.0; (w * h) as usize],
            },
            _ => vec![1.0; (w * h) as usize],
        };
        self.sample_buffers = self.read_sample_planes(fb.color[0], fb.depth, w, h);
        self.has_stencil = fb.stencil != Attachment::None;
        self.stencil = match fb.stencil {
            Attachment::Renderbuffer(r) => match self.objects.renderbuffers.get(&r) {
                Some(rb) if rb.stencil.len() == (w * h) as usize => rb.stencil.clone(),
                _ => vec![0; (w * h) as usize],
            },
            _ => vec![0; (w * h) as usize],
        };
    }

    /// glBindFramebuffer(GL_DRAW_FRAMEBUFFER or GL_FRAMEBUFFER, name).
    pub fn bind_draw_framebuffer(&mut self, name: u32) {
        if name == self.draw_framebuffer {
            return;
        }
        if self.draw_framebuffer != 0 {
            self.store_framebuffer();
        } else {
            let color = core::mem::take(&mut self.color);
            let depth = core::mem::take(&mut self.depth);
            self.window_framebuffer = Some((self.width, self.height, color, depth));
            self.window_stencil = Some(core::mem::take(&mut self.stencil));
        }
        self.draw_framebuffer = name;
        if name != 0 {
            self.objects.framebuffers.entry(name).or_default();
            self.load_framebuffer();
        } else if let Some((w, h, color, depth)) = self.window_framebuffer.take() {
            self.width = w;
            self.height = h;
            self.color = color;
            self.depth = depth;
            self.stencil = self.window_stencil.take().unwrap_or_default();
            self.has_stencil = true;
            self.extra_color.clear();
            self.color_floats = None;
            self.sample_buffers = None;
        }
    }

    /// An attachment of the bound framebuffer changed: write back and
    /// reload.
    pub fn framebuffer_changed(&mut self, name: u32) {
        if name != 0 && name == self.draw_framebuffer {
            self.store_framebuffer();
            self.load_framebuffer();
        }
    }

    /// Attach to framebuffer `name`: `point` is GL_COLOR_ATTACHMENTn,
    /// GL_DEPTH_ATTACHMENT, GL_STENCIL_ATTACHMENT or
    /// GL_DEPTH_STENCIL_ATTACHMENT.
    pub fn attach(&mut self, name: u32, point: u32, attachment: Attachment) {
        if name == self.draw_framebuffer {
            self.store_framebuffer();
        }
        let fb = self.objects.framebuffers.entry(name).or_default();
        match point {
            0x8CE0..=0x8CE7 => fb.color[(point - 0x8CE0) as usize] = attachment,
            0x8D00 => fb.depth = attachment,
            0x8D20 => fb.stencil = attachment,
            0x821A => {
                fb.depth = attachment;
                fb.stencil = attachment;
            }
            _ => return self.error_enum(),
        }
        if name == self.draw_framebuffer {
            self.load_framebuffer();
        }
    }

    pub fn error_enum(&mut self) {
        if self.error == GL_NO_ERROR {
            self.error = GL_INVALID_ENUM;
        }
    }

    /// glRenderbufferStorage of the bound renderbuffer.
    pub fn renderbuffer_storage(&mut self, format: u32, width: u32, height: u32) {
        self.renderbuffer_storage_multisample(0, format, width, height);
    }

    /// glRenderbufferStorageMultisample (`samples` 0: one).
    pub fn renderbuffer_storage_multisample(&mut self, samples: u32, format: u32, width: u32, height: u32) {
        let name = self.renderbuffer;
        if name == 0 || width > 16384 || height > 16384 {
            return;
        }
        if samples > super::textures::MAX_SAMPLES {
            return self.set_error(GL_INVALID_VALUE);
        }
        let rb = self.objects.renderbuffers.entry(name).or_default();
        rb.format = format;
        rb.width = width;
        rb.height = height;
        rb.samples = if samples == 0 { 0 } else { super::textures::storage_samples(samples) };
        let n = (width * height) as usize;
        rb.stencil = if super::objects::has_stencil(format) { vec![0; n] } else { Vec::new() };
        if is_depth_format(format) {
            rb.depth = vec![1.0; n];
            rb.color = Vec::new();
        } else if super::objects::has_stencil(format) {
            // GL_STENCIL_INDEX8.
            rb.color = Vec::new();
            rb.depth = Vec::new();
        } else {
            rb.color = vec![0; n];
            rb.depth = Vec::new();
        }
        let more = rb.samples.saturating_sub(1) as usize;
        rb.sample_color = vec![0; rb.color.len() * more];
        rb.sample_depth = vec![1.0; rb.depth.len() * more];
        let users: Vec<u32> = self
            .objects
            .framebuffers
            .iter()
            .filter(|(_, fb)| fb.color.contains(&Attachment::Renderbuffer(name)) || fb.depth == Attachment::Renderbuffer(name) || fb.stencil == Attachment::Renderbuffer(name))
            .map(|(n, _)| *n)
            .collect();
        for user in users {
            self.framebuffer_changed(user);
        }
    }

    /// The colour of the read framebuffer at (x, y) from the bottom left:
    /// the context's own when it is also the draw framebuffer.
    pub fn read_framebuffer_pixel(&self, x: i32, y: i32) -> Option<[f32; 4]> {
        if self.read_framebuffer == self.draw_framebuffer {
            return self.read(x, y);
        }
        if self.read_framebuffer == 0 {
            let (w, h, color, _) = self.window_framebuffer.as_ref()?;
            if x < 0 || y < 0 || x >= *w as i32 || y >= *h as i32 {
                return None;
            }
            let row = *h as i32 - 1 - y;
            return Some(crate::win32::raster::unpack_argb(color[(row as u32 * w + x as u32) as usize]));
        }
        let fb = self.objects.framebuffers.get(&self.read_framebuffer)?;
        let index = fb.read_buffer.checked_sub(0x8CE0).filter(|i| *i < 8).unwrap_or(0) as usize;
        match fb.color[index] {
            Attachment::Texture(t, level) | Attachment::Layer(t, level, _) => {
                let layer = match fb.color[index] {
                    Attachment::Layer(_, _, layer) => layer,
                    _ => 0,
                };
                let texture = self.textures.get(&t)?;
                let (w, h, texels) = texture.slice(level as usize, layer);
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    return None;
                }
                let at = (y as u32 * w + x as u32) as usize;
                if texture.samples > 1 && level == 0 {
                    // A resolve: the samples' average.
                    let start = layer as usize * (w * h) as usize + at;
                    let all = texture.texels.len();
                    let samples = core::iter::once(texels.get(at).copied()).chain((1..texture.samples as usize).map(|k| texture.sample_texels.get((k - 1) * all + start).copied()));
                    return Some(average(samples));
                }
                if let Some(f) = texture.slice_floats(level as usize, layer) {
                    return f.get(at).copied();
                }
                Some(crate::win32::raster::unpack_argb(*texels.get(at)?))
            }
            Attachment::Renderbuffer(r) => {
                let rb = self.objects.renderbuffers.get(&r)?;
                if x < 0 || y < 0 || x >= rb.width as i32 || y >= rb.height as i32 {
                    return None;
                }
                let row = rb.height as i32 - 1 - y;
                let at = (row as u32 * rb.width + x as u32) as usize;
                if rb.samples > 1 {
                    let n = rb.color.len();
                    let samples = core::iter::once(rb.color.get(at).copied()).chain((1..rb.samples as usize).map(|k| rb.sample_color.get((k - 1) * n + at).copied()));
                    return Some(average(samples));
                }
                Some(crate::win32::raster::unpack_argb(*rb.color.get(at)?))
            }
            Attachment::None => None,
        }
    }

    /// glBlitFramebuffer's colour: the read framebuffer's rectangle
    /// scaled into the draw framebuffer's (nearest texels).
    pub fn blit(&mut self, src: [i32; 4], dst: [i32; 4], mask: u32) {
        if mask & GL_COLOR_BUFFER_BIT == 0 {
            return;
        }
        let [sx0, sy0, sx1, sy1] = src;
        let [dx0, dy0, dx1, dy1] = dst;
        if dx1 == dx0 || dy1 == dy0 {
            return;
        }
        let mut writes = Vec::new();
        let (xa, xb) = (dx0.min(dx1), dx0.max(dx1));
        let (ya, yb) = (dy0.min(dy1), dy0.max(dy1));
        for y in ya.max(0)..yb.min(self.height as i32) {
            for x in xa.max(0)..xb.min(self.width as i32) {
                let u = (x as f32 + 0.5 - dx0 as f32) / (dx1 - dx0) as f32;
                let v = (y as f32 + 0.5 - dy0 as f32) / (dy1 - dy0) as f32;
                let sx = (sx0 as f32 + u * (sx1 - sx0) as f32).floor() as i32;
                let sy = (sy0 as f32 + v * (sy1 - sy0) as f32).floor() as i32;
                if let Some(c) = self.read_framebuffer_pixel(sx, sy) {
                    writes.push((x, y, c));
                }
            }
        }
        for (x, y, c) in writes {
            let row = self.height as i32 - 1 - y;
            let at = (row as u32 * self.width + x as u32) as usize;
            let packed = crate::win32::raster::pack_argb(c);
            self.color[at] = packed;
            // Into a multisample framebuffer: every sample.
            for plane in self.sample_buffers.iter_mut().flat_map(|s| s.color.iter_mut()) {
                if let Some(p) = plane.get_mut(at) {
                    *p = packed;
                }
            }
        }
    }

    /// glGenerateMipmap: each level half the one before (box filter).
    pub fn generate_mipmap(&mut self) {
        if self.draw_framebuffer != 0 {
            self.store_framebuffer();
        }
        let name = self.bound_texture;
        self.generate_mipmap_of(name);
    }

    /// glGenerateMipmap(target): the texture bound to it.
    pub fn generate_mipmap_of(&mut self, name: u32) {
        if self.draw_framebuffer != 0 {
            self.store_framebuffer();
        }
        if let Some(t) = self.textures.get_mut(&name) {
            t.generate_mipmaps();
        }
    }

    /// glCopyTexImage2D, glCopyTexSubImage2D and glCopyTexSubImage3D of
    /// a target other than GL_TEXTURE_2D: the read framebuffer's
    /// rectangle at (x, y) into the bound texture of `target` (a cube
    /// map's face by its own target, a 3D texture's slice or an array's
    /// layer by the offset's z): a whole level of `internal`
    /// (`offset` None), or a part of one.
    #[allow(clippy::too_many_arguments)]
    pub fn copy_to_target(&mut self, target: u32, level: u32, internal: Option<u32>, offset: Option<[i32; 3]>, x: i32, y: i32, width: u32, height: u32) {
        let name = self.bound_to(super::textures::binding_target(target));
        let Some(texture) = self.textures.get(&name).filter(|_| name != 0) else {
            return self.set_error(GL_INVALID_OPERATION);
        };
        let internal = internal.unwrap_or(texture.internal);
        let floats_kept = match offset {
            Some(_) => texture.level_floats(level as usize).is_some(),
            None => super::textures::is_float_format(internal),
        };
        let mut floats = Vec::with_capacity((width * height) as usize);
        for row in 0..height as i32 {
            for column in 0..width as i32 {
                floats.push(self.read_framebuffer_pixel(x + column, y + row).unwrap_or([0.0; 4]));
            }
        }
        let texels = floats.iter().map(|&c| crate::win32::raster::pack_argb(c)).collect();
        let up = super::textures::TexUpload { target, level, internal, size: [width, height, 1], offset, texels, floats: floats_kept.then_some(floats) };
        self.command(Cmd::TexUpload(Box::new(up)));
    }

    /// glCopyTexImage2D / glCopyTexSubImage2D: a rectangle of the
    /// framebuffer into the bound texture, at (`x0`, `y0`) in it.
    pub fn copy_to_texture(&mut self, level: u32, x0: i32, y0: i32, x: i32, y: i32, width: u32, height: u32, whole: bool) {
        let mut texels = Vec::with_capacity((width * height) as usize);
        for row in 0..height as i32 {
            for column in 0..width as i32 {
                let c = self.read_framebuffer_pixel(x + column, y + row).unwrap_or([0.0; 4]);
                texels.push(crate::win32::raster::pack_argb(c));
            }
        }
        if whole {
            self.command(Cmd::TexImage(level, width, height, texels));
        } else {
            self.command(Cmd::TexSubImage(level, x0, y0, width, height, texels));
        }
    }
}

/// Query targets counting what draws do.
pub const GL_SAMPLES_PASSED: u32 = 0x8914;
pub const GL_ANY_SAMPLES_PASSED: u32 = 0x8C2F;
pub const GL_ANY_SAMPLES_PASSED_CONSERVATIVE: u32 = 0x8D6A;
pub const GL_PRIMITIVES_GENERATED: u32 = 0x8C87;

impl Context {
    /// The attachment each fragment output goes to (by output; None for
    /// GL_NONE): the window's buffer 0, or a framebuffer object's
    /// glDrawBuffers.
    pub fn output_routes(&self) -> Vec<Option<usize>> {
        let route = |b: u32| match b {
            0 => None,
            0x8CE0..=0x8CE7 => Some((b - 0x8CE0) as usize),
            _ => Some(0),
        };
        if self.draw_framebuffer == 0 {
            return vec![self.window_draw_buffers.first().copied().and_then(route)];
        }
        match self.objects.framebuffers.get(&self.draw_framebuffer) {
            Some(fb) if !fb.draw_buffers.is_empty() => fb.draw_buffers.iter().map(|&b| route(b)).collect(),
            _ => vec![Some(0)],
        }
    }

    /// glDrawBuffers / glDrawBuffer.
    pub fn set_draw_buffers(&mut self, buffers: Vec<u32>) {
        if self.draw_framebuffer == 0 {
            self.window_draw_buffers = buffers;
            return;
        }
        if buffers.iter().any(|&b| b != 0 && !(0x8CE0..=0x8CE7).contains(&b)) {
            return self.set_error(GL_INVALID_OPERATION);
        }
        if let Some(fb) = self.objects.framebuffers.get_mut(&self.draw_framebuffer) {
            fb.draw_buffers = buffers;
        }
    }

    /// glReadBuffer.
    pub fn set_read_buffer(&mut self, buffer: u32) {
        if self.read_framebuffer == 0 {
            self.window_read_buffer = buffer;
            return;
        }
        if let Some(fb) = self.objects.framebuffers.get_mut(&self.read_framebuffer) {
            fb.read_buffer = buffer;
        }
    }

    /// The stencil buffer, the framebuffer's size.
    pub fn ensure_stencil(&mut self) {
        let n = (self.width * self.height) as usize;
        if self.stencil.len() != n {
            self.stencil = vec![0; n];
        }
    }

    /// glClear's stencil and extra draw buffers (the colour of buffer 0
    /// and depth are `Context::clear`'s).
    pub fn clear_more(&mut self, mask: u32) {
        let rect = self.clip_rect();
        let width = self.width;
        let pixels = move || (rect.y0..rect.y1).flat_map(move |y| (rect.x0..rect.x1).map(move |x| (y as u32 * width + x as u32) as usize));
        if mask & 0x0200 != 0 {
            // GL_ACCUM_BUFFER_BIT.
            self.clear_accum_buffer();
        }
        if mask & GL_STENCIL_BUFFER_BIT != 0 && self.has_stencil {
            self.ensure_stencil();
            let value = (self.clear_stencil & 0xFF) as u8;
            let mask = (self.stencil_state.write_mask[0] & 0xFF) as u8;
            for at in pixels() {
                if let Some(s) = self.stencil.get_mut(at) {
                    *s = (*s & !mask) | (value & mask);
                }
            }
        }
        if mask & GL_COLOR_BUFFER_BIT != 0 {
            let color = self.clear_color;
            let packed = crate::win32::raster::pack_argb(color);
            let routes = self.output_routes();
            for buffer in self.extra_color.iter_mut().filter(|b| routes.contains(&Some(b.attachment))) {
                for at in pixels() {
                    if let Some(c) = buffer.color.get_mut(at) {
                        *c = packed;
                    }
                    if let Some(f) = buffer.floats.as_mut().and_then(|f| f.get_mut(at)) {
                        *f = color;
                    }
                }
            }
            if let Some(floats) = self.color_floats.as_mut() {
                for at in pixels() {
                    if let Some(f) = floats.get_mut(at) {
                        *f = color;
                    }
                }
            }
        }
    }

    /// Whether a query counts the samples draws pass.
    pub fn counts_samples(&self) -> bool {
        [GL_SAMPLES_PASSED, GL_ANY_SAMPLES_PASSED, GL_ANY_SAMPLES_PASSED_CONSERVATIVE].iter().any(|t| self.active_queries.contains_key(t))
    }

    /// Add `n` samples passed to the active occlusion queries.
    pub fn count_samples(&mut self, n: u64) {
        for target in [GL_SAMPLES_PASSED, GL_ANY_SAMPLES_PASSED, GL_ANY_SAMPLES_PASSED_CONSERVATIVE] {
            let Some(&name) = self.active_queries.get(&target) else { continue };
            if let Some(q) = self.objects.queries.get_mut(&name) {
                q.result = if target == GL_SAMPLES_PASSED { q.result + n } else { u64::from(q.result != 0 || n != 0) };
            }
        }
    }

    /// Add primitives drawn to an active GL_PRIMITIVES_GENERATED query.
    pub fn count_primitives(&mut self, n: u64) {
        let Some(&name) = self.active_queries.get(&GL_PRIMITIVES_GENERATED) else { return };
        if let Some(q) = self.objects.queries.get_mut(&name) {
            q.result += n;
        }
    }

    /// Whether glBeginConditionalRender's query lets draws through.
    pub fn render_allowed(&self) -> bool {
        match self.conditional {
            Some(name) => self.objects.queries.get(&name).is_none_or(|q| q.result != 0),
            None => true,
        }
    }
}
