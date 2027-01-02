//! A frame shown again unchanged is not shaded again (#542).
//!
//! When VLC has no new picture it redisplays the last one every 80 ms:
//! glClear, the same planes uploaded again, the same uniforms and quad,
//! one draw, SwapBuffers. Shading that 1080p quad again cost more of the
//! host's CPU than decoding (#529). Here the window's colour buffer
//! remembers how its pixels were made, when that is simple enough to
//! name:
//!
//! - `Cleared`: a glClear of the whole colour buffer to one colour, and
//!   nothing else since;
//! - `Drawn`: that, then one draw whose every input hashed to `key` (the
//!   program, its uniforms, its textures' texels and parameters, the
//!   vertices after the vertex stage, viewport, blending and the rest of
//!   the per-fragment state: `Pass::frame_key`).
//!
//! A glClear that would clear to the colour a `Drawn` buffer was cleared
//! to is not done at once: it is pending, the pixels left as they are.
//! The next draw then either hashes to the same key, so the pixels it
//! would make are the ones there already and it is not shaded at all, or
//! it does not, and the clear is done first and the draw shaded as
//! before. Anything else that reads or writes the colour buffer before
//! that (glReadPixels, glCopyTexImage, SwapBuffers, a resize, any call
//! not known to leave the window's pixels alone: `class`) does the
//! pending clear first, so it sees the pixels the program asked for.
//!
//! A frame drawn without clearing first never becomes `Cleared`, so a
//! program that draws on top of its last frame is drawn as before: the
//! old pixels are an input that no key covers.
//!
//! The comparison costs a hash of the draw's inputs once per clear (the
//! first draw after it), the textures' texels the most of it: a 1080p
//! I420 frame's three planes are 12 MB, hashed on the draw helpers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

use super::glsl::Linked;

/// A whole-buffer clear: the colour as glClearColor gave it (bits) and
/// as it is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cleared {
    pub color: [u32; 4],
    pub packed: u32,
}

/// What the window's colour buffer holds, as far as it is known.
#[derive(Clone, Default)]
pub enum Physical {
    #[default]
    Unknown,
    Cleared(Cleared),
    /// Cleared, then one draw with this key; its program held, so that
    /// another program can't be made at its address meanwhile.
    Drawn(Cleared, u64, Rc<Linked>),
}

impl core::fmt::Debug for Physical {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Physical::Unknown => write!(f, "Unknown"),
            Physical::Cleared(c) => write!(f, "Cleared({c:?})"),
            Physical::Drawn(c, key, _) => write!(f, "Drawn({c:?}, {key:#x})"),
        }
    }
}

/// A context's record of its window's colour buffer.
#[derive(Clone, Debug, Default)]
pub struct Replay {
    pub physical: Physical,
    /// A clear not done yet: the buffer holds `Drawn`'s pixels.
    pub pending: Option<Cleared>,
    /// Draws shaded, and draws found already there (not shaded).
    pub shaded: u64,
    pub skipped: u64,
}

impl Replay {
    /// Whether the next draw's key is wanted: it may be found already
    /// there, or it is the first one after a clear.
    pub fn wants_key(&self) -> bool {
        self.pending.is_some() || matches!(self.physical, Physical::Cleared(_))
    }

    /// What is in the buffer is no longer known.
    pub fn forget(&mut self) {
        self.physical = Physical::Unknown;
    }
}

/// What a call can do to the window's colour buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Nothing: state, uploads, getters (the pixels are not read).
    Harmless,
    /// glClear (`Context::replay_clear`).
    Clear,
    /// A draw (`Context::begin_pass` decides).
    Draw,
    /// Reads the pixels: a pending clear is done first.
    Reads,
    /// Anything else: done first, and what is there is not known after.
    Other,
}

/// The class of the call `name` (a function of opengl32 or its
/// extensions; WGL and GDI's are `Harmless`: SwapBuffers does the
/// pending clear itself).
pub fn class(name: &str) -> Class {
    if name == "glClear" {
        return Class::Clear;
    }
    if ["glDrawArrays", "glDrawElements", "glDrawRangeElements", "glMultiDrawArrays", "glMultiDrawElements"].iter().any(|p| name.starts_with(p)) {
        return Class::Draw;
    }
    if ["glReadPixels", "glReadnPixels", "glCopyTexImage", "glCopyTexSubImage"].iter().any(|p| name.starts_with(p)) {
        return Class::Reads;
    }
    if !name.starts_with("gl") || name.starts_with("glu") {
        return if name.starts_with("glu") { Class::Other } else { Class::Harmless };
    }
    // State that only a later draw or clear reads, objects, uploads,
    // queries of state. (Not glDrawBuffer, glBindFramebuffer, glBlit...,
    // glAccum, glDrawPixels, glBitmap, glCopyPixels, glCallList, glBegin
    // and the rest: `Other`.)
    const HARMLESS: &[&str] = &[
        "glUniform", "glProgramUniform", "glVertexAttrib", "glGet", "glIs", "glTexParameter", "glTexImage", "glTexSubImage", "glTexStorage",
        "glCompressedTex", "glPixelStore", "glBindTexture", "glActiveTexture", "glClientActiveTexture", "glGenTextures", "glDeleteTextures",
        "glBindBuffer", "glBufferData", "glBufferSubData", "glGenBuffers", "glDeleteBuffers", "glMapBuffer", "glUnmapBuffer",
        "glFlushMappedBufferRange", "glBindVertexArray", "glGenVertexArrays", "glDeleteVertexArrays", "glEnableVertexAttribArray",
        "glDisableVertexAttribArray", "glUseProgram", "glViewport", "glScissor", "glEnable", "glDisable", "glBlendFunc", "glBlendEquation",
        "glBlendColor", "glClearColor", "glClearDepth", "glClearStencil", "glColorMask", "glDepthMask", "glDepthFunc", "glDepthRange",
        "glCullFace", "glFrontFace", "glHint", "glGenerateMipmap", "glBindSampler", "glSamplerParameter", "glGenSamplers", "glDeleteSamplers",
        "glPolygonMode", "glPolygonOffset", "glLineWidth", "glPointSize", "glStencilFunc", "glStencilOp", "glStencilMask", "glMatrixMode",
        "glLoadIdentity", "glLoadMatrix", "glMultMatrix", "glLoadTransposeMatrix", "glMultTransposeMatrix", "glOrtho", "glFrustum",
        "glPushMatrix", "glPopMatrix", "glTranslate", "glRotate", "glScale", "glColor", "glSecondaryColor", "glFogCoord", "glTexCoord",
        "glMultiTexCoord", "glNormal", "glTexEnv", "glShadeModel", "glAlphaFunc", "glVertexPointer",
        "glTexCoordPointer", "glNormalPointer", "glEnableClientState", "glDisableClientState", "glCreateShader", "glShaderSource",
        "glCompileShader", "glCreateProgram", "glAttachShader", "glDetachShader", "glLinkProgram", "glDeleteShader", "glDeleteProgram",
        "glBindAttribLocation", "glBindFragDataLocation", "glValidateProgram", "glFlush", "glFinish", "glPixelZoom",
    ];
    if HARMLESS.iter().any(|p| name.starts_with(p)) {
        Class::Harmless
    } else {
        Class::Other
    }
}

/// A hash of what a draw reads (`Pass::frame_key`): small values by their
/// Debug text, big ones (texels) as words (`words`).
pub struct Fold(u64);

const K: u64 = 0x9E37_79B9_7F4A_7C15;

impl Fold {
    pub fn new() -> Self {
        Fold(0xCBF2_9CE4_8422_2325)
    }

    pub fn u64(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(K).rotate_left(23);
    }

    /// Words (texels), their count too.
    pub fn words(&mut self, words: &[u32]) {
        self.u64(words.len() as u64);
        self.u64(words_hash(words));
    }

    /// `value` by its Debug text.
    pub fn debug(&mut self, value: &dyn core::fmt::Debug) {
        use core::fmt::Write;
        let _ = write!(self, "{value:?}|");
    }

    pub fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 31;
        h = h.wrapping_mul(K);
        h ^ (h >> 29)
    }
}

impl core::fmt::Write for Fold {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.u64(u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            // The length too: "a" and "a\0" differ.
            self.u64(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 59));
        }
        Ok(())
    }
}

/// Words hashed in four lanes (each step a bijection of its lane, so one
/// word changed always changes the hash). Big slices are cut into
/// parts hashed on the draw helpers.
pub fn words_hash(words: &[u32]) -> u64 {
    const PART: usize = 256 * 1024;
    if words.len() <= PART || crate::platform::parallel::threads() <= 1 {
        return lanes(words);
    }
    let parts = words.len().div_ceil(PART);
    let hashes: Vec<core::sync::atomic::AtomicU64> = (0..parts).map(|_| core::sync::atomic::AtomicU64::new(0)).collect();
    crate::platform::parallel::run(parts, &|i| {
        let _doing = std::doing("gl frame hash");
        let part = &words[i * PART..((i + 1) * PART).min(words.len())];
        hashes[i].store(lanes(part), core::sync::atomic::Ordering::Relaxed);
    });
    let mut fold = Fold::new();
    for h in &hashes {
        fold.u64(h.load(core::sync::atomic::Ordering::Relaxed));
    }
    fold.finish()
}

fn lanes(words: &[u32]) -> u64 {
    let mut lane = [K, K ^ 1, K ^ 2, K ^ 3];
    let mut chunks = words.chunks_exact(8);
    for c in &mut chunks {
        for (l, h) in lane.iter_mut().enumerate() {
            let v = u64::from(c[2 * l]) | (u64::from(c[2 * l + 1]) << 32);
            *h = (*h ^ v).wrapping_mul(K).rotate_left(29);
        }
    }
    let mut fold = Fold::new();
    for h in lane {
        fold.u64(h);
    }
    for &w in chunks.remainder() {
        fold.u64(u64::from(w));
    }
    fold.finish()
}

use super::context::{Context, Texture, GL_ACCUM_BUFFER_BIT, GL_BACK, GL_COLOR_BUFFER_BIT, GL_DEPTH_BUFFER_BIT, GL_STENCIL_BUFFER_BIT};
use crate::win32::raster;

impl Context {
    /// The clear a glClear of `mask` would be, when it clears the whole
    /// window's colour buffer (and only it, of the colour buffers) to one
    /// colour: no scissor cutting it, every channel written, one sample,
    /// no framebuffer object, run now (not compiled into a list).
    fn whole_clear(&self, mask: u32) -> Option<Cleared> {
        let known = GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT | GL_ACCUM_BUFFER_BIT;
        let whole = raster::Rect::new(0, 0, self.width as i32, self.height as i32);
        let plain = mask & GL_COLOR_BUFFER_BIT != 0
            && mask & !known == 0
            && self.recording.is_none()
            && self.primitive.is_none()
            && self.draw_framebuffer == 0
            && self.read_framebuffer == 0
            && self.window_framebuffer.is_none()
            && self.sample_buffers.is_none()
            && self.extra_color.is_empty()
            && self.color_floats.is_none()
            && self.window_draw_buffers == [GL_BACK]
            && self.blend.write_mask == 0xF
            && self.render_allowed()
            && !self.picking()
            && self.width > 0
            && self.height > 0
            && self.color.len() == (self.width * self.height) as usize
            && self.clip_rect() == whole;
        plain.then(|| Cleared { color: self.clear_color.map(f32::to_bits), packed: raster::pack_argb(self.clear_color) })
    }

    /// glClear of `mask` through opengl32 (#542): true when done here
    /// (left pending, or done and remembered), false when the call is to
    /// be run as any other.
    pub fn replay_clear(&mut self, mask: u32) -> bool {
        let Some(clear) = self.whole_clear(mask) else {
            self.replay_materialize();
            self.replay.forget();
            return false;
        };
        let rest = mask & !GL_COLOR_BUFFER_BIT;
        if matches!(&self.replay.physical, Physical::Drawn(was, _, _) if *was == clear) {
            // The pixels there began with this very clear: it waits for
            // the draw.
            self.replay.pending = Some(clear);
            if rest != 0 {
                self.command(super::context::Cmd::Clear(rest));
            }
            return true;
        }
        // Cleared now; one pending before is cleared over.
        self.replay.pending = None;
        self.command(super::context::Cmd::Clear(mask));
        self.replay.physical = Physical::Cleared(clear);
        true
    }

    /// Do the pending clear, if any (the pixels are about to be read or
    /// changed some other way than by the draw it waited for).
    pub fn replay_materialize(&mut self) {
        let Some(clear) = self.replay.pending.take() else { return };
        if self.draw_framebuffer != 0 || self.window_framebuffer.is_some() || self.color.len() != (self.width * self.height) as usize {
            // Not the window's buffer in place (not expected: whatever
            // moves it comes through `Other` first).
            self.replay.forget();
            return;
        }
        fill(&mut self.color, clear.packed);
        self.replay.physical = Physical::Cleared(clear);
    }

    /// Before a call of class `class` (not Clear or Draw).
    pub fn replay_before(&mut self, class: Class) {
        match class {
            Class::Harmless | Class::Clear | Class::Draw => {}
            Class::Reads => self.replay_materialize(),
            Class::Other => {
                self.replay_materialize();
                self.replay.forget();
            }
        }
    }

    /// A draw about to be shaded whose inputs hash to `key` (None: not
    /// one this can name): whether it is skipped, its pixels already
    /// there. The pass's colour buffer is `color` (taken out of the
    /// context).
    pub(super) fn replay_draw(&mut self, key: Option<(u64, Rc<Linked>)>, color: &mut [u32]) -> bool {
        if let Some(clear) = self.replay.pending.take() {
            if let (Physical::Drawn(was, had, _), Some((key, _))) = (&self.replay.physical, &key) {
                if *was == clear && had == key {
                    self.replay.skipped += 1;
                    if super::api::frames::trace() {
                        super::api::frames::found_there();
                    }
                    return true;
                }
            }
            fill(color, clear.packed);
            self.replay.physical = Physical::Cleared(clear);
        }
        self.replay.shaded += 1;
        self.replay.physical = match (&self.replay.physical, key) {
            (Physical::Cleared(clear), Some((key, linked))) => Physical::Drawn(*clear, key, linked),
            _ => Physical::Unknown,
        };
        false
    }
}

/// Fill a colour buffer, a big one in bands on the processors (as a
/// clear is).
fn fill(color: &mut [u32], packed: u32) {
    const BAND: usize = 256 * 1024;
    if color.len() < 2 * BAND || crate::platform::parallel::threads() <= 1 {
        color.fill(packed);
        return;
    }
    let parts: Vec<std::sync::Mutex<Option<&mut [u32]>>> = color.chunks_mut(BAND).map(|p| std::sync::Mutex::new(Some(p))).collect();
    crate::platform::parallel::run(parts.len(), &|i| {
        let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
        let _doing = std::doing("gl clear");
        part.fill(packed);
    });
}

impl Texture {
    /// Fold what sampling the texture reads into `h`: false when it has
    /// something not hashed here (the draw is then not named).
    pub(super) fn frame_key(&self, h: &mut Fold) -> bool {
        // Every field named, so that a new one is thought about here.
        let Texture {
            width,
            height,
            texels,
            min_filter,
            mag_filter,
            wrap_s,
            wrap_t,
            border,
            internal,
            levels,
            depth,
            compare_func,
            target,
            layers,
            floats,
            float_levels,
            wrap_r,
            compare_mode,
            lod,
            swizzle,
            max_level,
            base_level,
            priority: _,
            auto_mipmap,
            sampler_object,
            samples,
            fixed_samples,
            sample_texels,
            sample_floats,
            sample_depth,
            level_formats,
            level_borders,
            stencil_levels,
            // Only for glGetCompressedTexImage.
            compressed_blocks: _,
        } = self;
        if depth.is_some() || floats.is_some() || float_levels.iter().any(Option::is_some) || *samples != 0 || sample_floats.is_some() || !sample_texels.is_empty() || !sample_depth.is_empty() {
            return false;
        }
        if level_borders.iter().any(Option::is_some) || stencil_levels.iter().any(Option::is_some) {
            return false;
        }
        h.debug(&(width, height, min_filter, mag_filter, wrap_s, wrap_t, wrap_r, border, internal));
        h.debug(&(compare_func, compare_mode, target, layers, lod, swizzle, max_level, base_level));
        h.debug(&(auto_mipmap, sampler_object, fixed_samples, level_formats));
        h.words(texels);
        h.u64(levels.len() as u64);
        for (w, hh, texels) in levels {
            h.debug(&(w, hh));
            h.words(texels);
        }
        true
    }
}
