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

/// Rows turned over (bottom-first and top-first are each other's flips).
fn flip<T: Copy>(data: &[T], width: u32, height: u32) -> Vec<T> {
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

    /// Write the colour and depth drawn into the bound framebuffer object
    /// back to its attachments.
    pub fn store_framebuffer(&mut self) {
        let name = self.draw_framebuffer;
        let Some(fb) = self.objects.framebuffers.get(&name).cloned() else { return };
        let (w, h) = (self.width, self.height);
        match fb.color[0] {
            Attachment::Texture(t, level) => {
                let pixels = flip(&self.color, w, h);
                if let Some(texture) = self.textures.get_mut(&t) {
                    let target = match level {
                        0 => Some(&mut texture.texels),
                        l => texture.levels.get_mut(l as usize - 1).map(|(_, _, t)| t),
                    };
                    if let Some(target) = target.filter(|t| t.len() == pixels.len()) {
                        *target = pixels;
                    }
                }
            }
            Attachment::Renderbuffer(r) => {
                if let Some(rb) = self.objects.renderbuffers.get_mut(&r).filter(|rb| !rb.is_depth()) {
                    if rb.color.len() == self.color.len() {
                        rb.color.copy_from_slice(&self.color);
                    }
                }
            }
            Attachment::None => {}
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
    }

    /// Make the context's buffers the bound framebuffer object's.
    fn load_framebuffer(&mut self) {
        let name = self.draw_framebuffer;
        let Some(fb) = self.objects.framebuffers.get(&name).cloned() else { return };
        let size = fb.color.iter().chain([&fb.depth]).find_map(|a| self.attachment_size(*a));
        let (w, h) = size.unwrap_or((1, 1));
        self.width = w;
        self.height = h;
        self.color = match fb.color[0] {
            Attachment::Texture(t, level) => match self.textures.get(&t) {
                Some(texture) => {
                    let (tw, th, texels) = texture.level(level as usize);
                    if (tw, th) == (w, h) {
                        flip(texels, w, h)
                    } else {
                        vec![0; (w * h) as usize]
                    }
                }
                None => vec![0; (w * h) as usize],
            },
            Attachment::Renderbuffer(r) => match self.objects.renderbuffers.get(&r) {
                Some(rb) if rb.color.len() == (w * h) as usize => rb.color.clone(),
                _ => vec![0; (w * h) as usize],
            },
            Attachment::None => vec![0; (w * h) as usize],
        };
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
        let name = self.renderbuffer;
        if name == 0 || width > 16384 || height > 16384 {
            return;
        }
        let rb = self.objects.renderbuffers.entry(name).or_default();
        rb.format = format;
        rb.width = width;
        rb.height = height;
        let n = (width * height) as usize;
        if is_depth_format(format) {
            rb.depth = vec![1.0; n];
            rb.color = Vec::new();
        } else if format == 0x8D48 {
            // GL_STENCIL_INDEX8.
            rb.stencil = vec![0; n];
        } else {
            rb.color = vec![0; n];
            rb.depth = Vec::new();
        }
        let users: Vec<u32> = self
            .objects
            .framebuffers
            .iter()
            .filter(|(_, fb)| fb.color.contains(&Attachment::Renderbuffer(name)) || fb.depth == Attachment::Renderbuffer(name))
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
        match fb.color[0] {
            Attachment::Texture(t, level) => {
                let (w, h, texels) = self.textures.get(&t)?.level(level as usize);
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    return None;
                }
                Some(crate::win32::raster::unpack_argb(texels[(y as u32 * w + x as u32) as usize]))
            }
            Attachment::Renderbuffer(r) => {
                let rb = self.objects.renderbuffers.get(&r)?;
                if x < 0 || y < 0 || x >= rb.width as i32 || y >= rb.height as i32 {
                    return None;
                }
                let row = rb.height as i32 - 1 - y;
                Some(crate::win32::raster::unpack_argb(*rb.color.get((row as u32 * rb.width + x as u32) as usize)?))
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
            self.color[(row as u32 * self.width + x as u32) as usize] = crate::win32::raster::pack_argb(c);
        }
    }

    /// glGenerateMipmap: each level half the one before (box filter).
    pub fn generate_mipmap(&mut self) {
        if self.draw_framebuffer != 0 {
            self.store_framebuffer();
        }
        let Some(t) = self.textures.get_mut(&self.bound_texture) else { return };
        t.levels.clear();
        let (mut w, mut h, mut texels) = (t.width, t.height, t.texels.clone());
        while w > 1 || h > 1 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut next = Vec::with_capacity((nw * nh) as usize);
            for y in 0..nh {
                for x in 0..nw {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                        let c = crate::win32::raster::unpack_argb(texels[(sy * w + sx) as usize]);
                        for i in 0..4 {
                            sum[i] += c[i] / 4.0;
                        }
                    }
                    next.push(crate::win32::raster::pack_argb(sum));
                }
            }
            t.levels.push((nw, nh, next.clone()));
            (w, h, texels) = (nw, nh, next);
        }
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
