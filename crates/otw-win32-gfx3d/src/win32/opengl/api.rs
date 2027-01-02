//! The OpenGL, WGL and GLU entry points: arguments read by signature,
//! guest memory read into commands for the context (`context`), contexts
//! made current per thread, and frames shown in their windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::context::{self as gl, Cmd, Context, GlVertex};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod arrays;
mod signature;
mod transfer;
mod values;
mod wgl;

use self::arrays::*;
pub use self::signature::*;
pub use self::transfer::*;
pub(super) use self::values::*;
pub(super) use self::wgl::*;

/// OpenGL, WGL and GLU in the DLL registry (#401): floats and doubles
/// on a 32-bit program's stack, in registers for a 64-bit one.
pub struct OpenGl;

/// What `leaves` registers.
pub static DLL: OpenGl = OpenGl;

impl crate::win32::dlls::Dll for OpenGl {
    fn name(&self) -> &'static str {
        "opengl"
    }

    fn order(&self) -> u8 {
        40
    }

    fn wide32_arg_count(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count(text, false))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some(call(ctx, memory, text, &wide, false))
    }

    fn arg_count64(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count(text, true))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(call(ctx, memory, text, args, true))
    }
}

#[derive(Clone, Copy, Debug)]
enum Value {
    Int(u64),
    Float(f32),
    Double(f64),
}

/// Arguments read by signature.
///
/// On ARM64 (`x64 && memory.is_arm64()`), the CPU runner supplies `raw` as
/// `[X0..X7, stack[0], stack[1], ...]` of length `arg_count(name, true) ==
/// sig.len()`, and `memory.xmm(0..8)` returns `Q0..Q7` low 64 bits. Under
/// AAPCS64, integer and floating-point registers advance independently
/// (`int_reg < 8 => raw[int_reg]`, `fp_reg < 8 => memory.xmm(fp_reg)`), and
/// any >8 overflow shares `raw[8 + stack_slot]`. Since `stack_slot > 0`
/// implies `int_count > 8` or `fp_count > 8`, `8 + stack_slot <= sig.len()`
/// holds for every signature without altering `arg_count`.
pub(super) struct Args(Vec<Value>);

impl Args {
    pub(super) fn read(sig: &str, raw: &[u64], x64: bool, memory: &mut dyn GuestMemory) -> Args {
        let mut values = Vec::with_capacity(sig.len());
        let arm64 = x64 && memory.is_arm64();
        let mut slot = 0usize;
        let mut int_reg = 0usize;
        let mut fp_reg = 0usize;
        let mut stack_slot = 0usize;
        let raw_at = |i: usize| raw.get(i).copied().unwrap_or(0);
        for (index, kind) in sig.chars().enumerate() {
            let value = if arm64 {
                match kind {
                    'f' if fp_reg < 8 => {
                        let bits = memory.xmm(fp_reg) as u32;
                        fp_reg += 1;
                        Value::Float(f32::from_bits(bits))
                    }
                    'd' if fp_reg < 8 => {
                        let bits = memory.xmm(fp_reg);
                        fp_reg += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    'f' => {
                        let bits = raw_at(8 + stack_slot) as u32;
                        stack_slot += 1;
                        Value::Float(f32::from_bits(bits))
                    }
                    'd' => {
                        let bits = raw_at(8 + stack_slot);
                        stack_slot += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    _ if int_reg < 8 => {
                        let v = raw_at(int_reg);
                        int_reg += 1;
                        Value::Int(v)
                    }
                    _ => {
                        let v = raw_at(8 + stack_slot);
                        stack_slot += 1;
                        Value::Int(v)
                    }
                }
            } else if x64 {
                match kind {
                    'f' if index < 4 => Value::Float(f32::from_bits(memory.xmm(index) as u32)),
                    'd' if index < 4 => Value::Double(f64::from_bits(memory.xmm(index))),
                    'f' => Value::Float(f32::from_bits(raw_at(index) as u32)),
                    'd' => Value::Double(f64::from_bits(raw_at(index))),
                    _ => Value::Int(raw_at(index)),
                }
            } else {
                match kind {
                    'f' => Value::Float(f32::from_bits(raw_at(slot) as u32)),
                    'd' => {
                        let bits = (raw_at(slot) & 0xFFFF_FFFF) | (raw_at(slot + 1) << 32);
                        slot += 1;
                        Value::Double(f64::from_bits(bits))
                    }
                    'q' => {
                        let bits = (raw_at(slot) & 0xFFFF_FFFF) | (raw_at(slot + 1) << 32);
                        slot += 1;
                        Value::Int(bits)
                    }
                    _ => Value::Int(raw_at(slot) & 0xFFFF_FFFF),
                }
            };
            slot += 1;
            values.push(value);
        }
        Args(values)
    }

    pub(super) fn u(&self, i: usize) -> u32 {
        match self.0.get(i) {
            Some(Value::Int(v)) => *v as u32,
            Some(Value::Float(f)) => *f as i32 as u32,
            Some(Value::Double(d)) => *d as i32 as u32,
            None => 0,
        }
    }

    /// A pointer argument, whole: a 64-bit program's array, string or
    /// buffer may be above 4 GiB, where `u` reads its low half (#2226).
    pub(super) fn p(&self, i: usize) -> u64 {
        match self.0.get(i) {
            Some(Value::Int(v)) => *v,
            _ => u64::from(self.u(i)),
        }
    }

    /// A handle of OTW's own (a context, a quadric), whole: they are small
    /// numbers, so a value above 4 GiB is none of them (u32::MAX, never
    /// one), though its low half may be one (#2226).
    pub(super) fn h(&self, i: usize) -> u32 {
        u32::try_from(self.p(i)).unwrap_or(u32::MAX)
    }

    pub(super) fn i(&self, i: usize) -> i32 {
        self.u(i) as i32
    }

    pub(super) fn f(&self, i: usize) -> f32 {
        self.d(i) as f32
    }

    pub(super) fn d(&self, i: usize) -> f64 {
        match self.0.get(i) {
            Some(Value::Int(v)) => *v as u32 as i32 as f64,
            Some(Value::Float(f)) => *f as f64,
            Some(Value::Double(d)) => *d,
            None => 0.0,
        }
    }
}

/// Client-side state of a context: arrays and pixel storage.
#[derive(Clone, Debug, Default)]
pub(super) struct Client {
    pub(super) vertex: Array,
    pub(super) color: Array,
    pub(super) secondary_color: Array,
    pub(super) texcoord: Array,
    pub(super) normal: Array,
    pub(super) fog: Array,
    /// glEdgeFlagPointer's array.
    pub(super) edge: Array,
    /// Texture units 1-7's coordinate arrays, and glClientActiveTexture's
    /// unit (0-7).
    pub(super) multi: [Array; 7],
    pub(super) client_active: u32,
    /// glPixelStore's unpack and pack modes (`packing`).
    pub(super) unpack: super::packing::PixelStore,
    pub(super) pack: super::packing::PixelStore,
    next_list: u32,
    next_texture: u32,
    /// glPushClientAttrib's stack: its mask, the arrays and pixel storage,
    /// and GL_ARRAY_BUFFER's binding.
    client_attribs: Vec<(u32, Box<Client>, u32)>,
    /// Single-buffered: glFlush shows the picture.
    single_buffered: bool,
    swap_interval: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Array {
    pub(super) enabled: bool,
    pub(super) size: u32,
    pub(super) kind: u32,
    pub(super) stride: u32,
    /// An address, or an offset into `buffer`.
    /// (Whole: a 64-bit program's array may be above 4 GiB, #2226.)
    pub(super) pointer: u64,
    /// The GL_ARRAY_BUFFER bound when the pointer was set (0: none).
    pub(super) buffer: u32,
}

impl Client {
    /// The arrays and pixel storage glPushClientAttrib keeps.
    fn client_state(&self) -> Client {
        Client {
            vertex: self.vertex,
            color: self.color,
            secondary_color: self.secondary_color,
            texcoord: self.texcoord,
            normal: self.normal,
            fog: self.fog,
            edge: self.edge,
            multi: self.multi,
            client_active: self.client_active,
            unpack: self.unpack,
            pack: self.pack,
            ..Client::default()
        }
    }

    /// The texture coordinate array of the client-active unit.
    pub(super) fn texcoord_array(&mut self) -> &mut Array {
        match self.client_active {
            0 => &mut self.texcoord,
            n => &mut self.multi[(n as usize - 1).min(6)],
        }
    }
}

const GL_VERTEX_ARRAY: u32 = 0x8074;
const GL_NORMAL_ARRAY: u32 = 0x8075;
const GL_COLOR_ARRAY: u32 = 0x8076;
const GL_TEXTURE_COORD_ARRAY: u32 = 0x8078;
const GL_EDGE_FLAG_ARRAY: u32 = 0x8079;
const GL_FOG_COORD_ARRAY: u32 = 0x8457;
const GL_SECONDARY_COLOR_ARRAY: u32 = 0x845E;

const GL_BYTE: u32 = 0x1400;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_SHORT: u32 = 0x1402;
const GL_UNSIGNED_SHORT: u32 = 0x1403;
const GL_INT: u32 = 0x1404;
const GL_UNSIGNED_INT: u32 = 0x1405;
const GL_FLOAT: u32 = 0x1406;
const GL_DOUBLE: u32 = 0x140A;

/// Per-process OpenGL state.
#[derive(Default)]
pub struct State {
    contexts: HashMap<u32, (Context, Client)>,
    next_context: u32,
    /// Each thread's current context and DC.
    current: HashMap<u32, (u32, u32)>,
    /// Pixel formats set on windows (and on DCs without one).
    formats: HashMap<u32, u32>,
    /// Strings handed out (glGetString, gluErrorString...), by text.
    strings: HashMap<String, u32>,
    quadrics: HashMap<u32, super::glu::Quadric>,
    next_quadric: u32,
    /// Contexts sharing their objects (wglShareLists, the share context
    /// of wglCreateContextAttribsARB): each one's group (by its first
    /// member), and the member each group's objects are in now.
    share_groups: HashMap<u32, u32>,
    share_holder: HashMap<u32, u32>,
    /// Shaders compiled before, by stage and source: VLC compiles the
    /// same few again each time it loops a clip (a new context each
    /// time), 10 ms each (#214).
    compiled: HashMap<(super::glsl::StageKind, String), Result<super::glsl::Unit, String>>,
}

/// The most shaders [`State::compiled`] keeps (a program that makes
/// shaders from changing text must not fill memory with them).
const COMPILED_KEPT: usize = 64;

/// A shader compiled before from this stage and source (`glCompileShader`).
pub(super) fn compiled_before(ctx: &ApiContext, stage: super::glsl::StageKind, source: &str) -> Option<Result<super::glsl::Unit, String>> {
    ctx.shared.borrow().ext.get::<State>().compiled.get(&(stage, source.to_string())).cloned()
}

/// Keep a compiled shader for the next `glCompileShader` of its source.
pub(super) fn remember_compiled(ctx: &ApiContext, stage: super::glsl::StageKind, source: String, unit: Result<super::glsl::Unit, String>) {
    let mut shared = ctx.shared.borrow_mut();
    let compiled = &mut shared.ext.get_mut::<State>().compiled;
    if compiled.len() >= COMPILED_KEPT {
        compiled.clear();
    }
    compiled.insert((stage, source), unit);
}

/// What contexts of a share group have in common: textures, display
/// lists, buffers, shaders, programs, renderbuffers, samplers and the
/// names they take. They live in one member at a time, moved into the
/// one a call runs on (`State::share_into`).
#[derive(Default)]
struct Shared {
    textures: HashMap<u32, gl::Texture>,
    lists: HashMap<u32, Vec<Cmd>>,
    buffers: HashMap<u32, super::objects::Buffer>,
    shaders: HashMap<u32, super::objects::ShaderObject>,
    programs: HashMap<u32, super::objects::ProgramObject>,
    renderbuffers: HashMap<u32, super::objects::Renderbuffer>,
    samplers: HashMap<u32, super::textures::SamplerParams>,
    names: [u32; 6],
}

impl Shared {
    fn take(c: &mut Context, client: &mut Client) -> Shared {
        let o = &mut c.objects;
        Shared {
            textures: core::mem::take(&mut c.textures),
            lists: core::mem::take(&mut c.lists),
            buffers: core::mem::take(&mut o.buffers),
            shaders: core::mem::take(&mut o.shaders),
            programs: core::mem::take(&mut o.programs),
            renderbuffers: core::mem::take(&mut o.renderbuffers),
            samplers: core::mem::take(&mut o.samplers),
            names: [o.next_buffer, o.next_shader, o.next_renderbuffer, o.next_sampler, client.next_texture, client.next_list],
        }
    }

    /// Into `c`, keeping what it has made meanwhile.
    fn put(self, c: &mut Context, client: &mut Client) {
        c.textures.extend(self.textures);
        c.lists.extend(self.lists);
        let o = &mut c.objects;
        o.buffers.extend(self.buffers);
        o.shaders.extend(self.shaders);
        o.programs.extend(self.programs);
        o.renderbuffers.extend(self.renderbuffers);
        o.samplers.extend(self.samplers);
        let [b, s, r, sm, t, l] = self.names;
        o.next_buffer = o.next_buffer.max(b);
        o.next_shader = o.next_shader.max(s);
        o.next_renderbuffer = o.next_renderbuffer.max(r);
        o.next_sampler = o.next_sampler.max(sm);
        client.next_texture = client.next_texture.max(t);
        client.next_list = client.next_list.max(l);
    }
}

impl State {
    /// Make `member` share `with`'s objects (its own join them).
    pub(super) fn share(&mut self, with: u32, member: u32) -> bool {
        if with == member || !self.contexts.contains_key(&with) || !self.contexts.contains_key(&member) {
            return with == member;
        }
        let group = *self.share_groups.entry(with).or_insert(with);
        self.share_holder.entry(group).or_insert(with);
        // Its own objects go into the group.
        let holder = self.share_holder[&group];
        if let Some((c, client)) = self.contexts.get_mut(&member) {
            let own = Shared::take(c, client);
            if let Some((h, hclient)) = self.contexts.get_mut(&holder) {
                own.put(h, hclient);
            }
        }
        self.share_groups.insert(member, group);
        true
    }

    /// Move the objects of `handle`'s share group into it.
    fn share_into(&mut self, handle: u32) {
        let Some(&group) = self.share_groups.get(&handle) else { return };
        let holder = self.share_holder.get(&group).copied().unwrap_or(handle);
        if holder != handle {
            if let Some(shared) = self.contexts.get_mut(&holder).map(|(c, client)| Shared::take(c, client)) {
                if let Some((c, client)) = self.contexts.get_mut(&handle) {
                    shared.put(c, client);
                }
            }
        }
        self.share_holder.insert(group, handle);
    }

    /// A context is deleted: its group's objects go to another member.
    fn unshare(&mut self, handle: u32) {
        let Some(group) = self.share_groups.remove(&handle) else { return };
        let next = self.share_groups.iter().find(|(_, g)| **g == group).map(|(h, _)| *h);
        match next {
            Some(next) => {
                if self.share_holder.get(&group) == Some(&handle) {
                    if let Some(shared) = self.contexts.get_mut(&handle).map(|(c, client)| Shared::take(c, client)) {
                        if let Some((c, client)) = self.contexts.get_mut(&next) {
                            shared.put(c, client);
                        }
                    }
                    self.share_holder.insert(group, next);
                }
            }
            None => {
                self.share_holder.remove(&group);
            }
        }
    }
    pub(super) fn new_quadric(&mut self) -> u32 {
        self.next_quadric += 1;
        let handle = 0x0002_0000 + self.next_quadric;
        self.quadrics.insert(handle, super::glu::Quadric::default());
        handle
    }

    pub(super) fn delete_quadric(&mut self, handle: u32) {
        self.quadrics.remove(&handle);
    }

    pub(super) fn change_quadric(&mut self, handle: u32, change: impl FnOnce(&mut super::glu::Quadric)) {
        if let Some(q) = self.quadrics.get_mut(&handle) {
            change(q);
        }
    }

    pub(super) fn quadric(&self, handle: u32) -> Option<super::glu::Quadric> {
        self.quadrics.get(&handle).copied()
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "opengl::State({} contexts)", self.contexts.len())
    }
}

pub(super) fn trace() -> bool {
    std::env::var_os("OTW_TRACE_GL").is_some()
}

/// OTW_TRACE_GL_FRAMES: where a program's OpenGL time goes, frame by
/// frame (one line per SwapBuffers: the time in uploads, draws, the swap
/// and the rest of the calls, and the time since the last frame).
pub mod frames {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use std::{cell::RefCell, time::Instant};

    pub fn trace() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("OTW_TRACE_GL_FRAMES").is_some())
    }

    #[derive(Default)]
    struct Stats {
        frame: u64,
        /// Microseconds: uploads, draws, clears, the swap, the rest, and of
        /// the rest the blits (wgpu presents a frame with one).
        us: [u64; 6],
        last: Option<Instant>,
        /// The frame's uploads, sampled and hashed (`uploaded`): the same
        /// from one swap to the next when a picture is shown again (VLC
        /// redraws its last one every 80 ms), not a new one.
        picture: u64,
        /// Draws found already in the framebuffer, not shaded (#542).
        found: u64,
    }

    /// A draw's pixels were found there already (`replay`).
    pub fn found_there() {
        STATS.with(|s| s.borrow_mut().found += 1);
    }

    /// Fold an upload's texels into the frame's picture hash: one texel
    /// in 61 and the count (a 1080p frame's planes are hashed in well
    /// under a millisecond).
    pub fn uploaded(texels: &[u32]) {
        STATS.with(|s| {
            let mut s = s.borrow_mut();
            let mut h = s.picture ^ texels.len() as u64;
            for &t in texels.iter().step_by(61) {
                h = (h ^ u64::from(t)).wrapping_mul(0x100_0000_01b3);
            }
            s.picture = h.rotate_left(1);
        });
    }

    thread_local! {
        static STATS: RefCell<Stats> = RefCell::new(Stats::default());
    }

    /// What kind of call a name is (an index into `Stats::us`).
    fn kind(name: &str) -> usize {
        if name.starts_with("glTex") && name.contains("Image") {
            0
        } else if name.starts_with("glDraw") {
            1
        } else if name == "glClear" {
            2
        } else if name.contains("SwapBuffers") || name == "wglSwapLayerBuffers" {
            3
        } else {
            4
        }
    }

    /// Times one call; a swap ends the frame and logs it.
    pub struct Timed {
        name: &'static str,
        kind: usize,
        blit: bool,
        started: Instant,
    }

    impl Timed {
        pub fn start(name: &str) -> Self {
            let kind = kind(name);
            // Only the swap's name is printed.
            Self { name: if kind == 3 { "SwapBuffers" } else { "" }, kind, blit: name == "glBlitFramebuffer", started: Instant::now() }
        }
    }

    impl Drop for Timed {
        fn drop(&mut self) {
            let us = self.started.elapsed().as_micros() as u64;
            let line = STATS.with(|s| {
                let mut s = s.borrow_mut();
                s.us[self.kind] += us;
                if self.blit {
                    s.us[5] += us;
                }
                if self.kind != 3 {
                    return None;
                }
                let now = Instant::now();
                let since = s.last.map_or(0, |l| now.duration_since(l).as_micros() as u64);
                s.frame += 1;
                let line = format!(
                    "[gl frames] {} {}: upload {} us, draw {} us, clear {} us, swap {} us, other {} us; {} us since the last; picture {:016x}{}{}{}",
                    self.name,
                    s.frame,
                    s.us[0],
                    s.us[1],
                    s.us[2],
                    s.us[3],
                    s.us[4],
                    since,
                    s.picture,
                    if s.found > 0 { format!("; {} draws found there", s.found) } else { String::new() },
                    if s.us[5] > 0 { format!("; of the other, blits {} us", s.us[5]) } else { String::new() },
                    crate::win32::opengl::profile::take()
                );
                s.found = 0;
                s.us = [0; 6];
                s.picture = 0;
                s.last = Some(now);
                Some(line)
            });
            // Printed without the process's lock: a line on the bare-metal
            // kernel's serial port takes about 3 ms, and printed with it
            // the trace was most of SwapBuffers' hold of the lock (#202).
            if let Some(line) = line {
                crate::kernel::lock::released(|| eprintln!("{line}"));
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        fn picture_of(uploads: &[&[u32]]) -> u64 {
            STATS.with(|s| s.borrow_mut().picture = 0);
            for texels in uploads {
                uploaded(texels);
            }
            STATS.with(|s| s.borrow().picture)
        }

        /// #181: a frame's picture hash tells a picture shown again (VLC
        /// redraws its last one every 80 ms) from a new one.
        #[test]
        fn the_same_uploads_hash_the_same_and_a_changed_one_differently() {
            let y: Vec<u32> = (0..1920 * 4).collect();
            let mut moved = y.clone();
            moved[61 * 7] ^= 1;
            let uv = vec![0x80u32; 960 * 2];
            let shown = picture_of(&[&y, &uv, &uv]);
            assert_ne!(shown, 0);
            assert_eq!(picture_of(&[&y, &uv, &uv]), shown, "the same picture again");
            assert_ne!(picture_of(&[&moved, &uv, &uv]), shown, "a texel it samples changed");
            assert_ne!(picture_of(&[&uv, &y, &uv]), shown, "the planes in another order");
        }
    }
}

/// A string in guest memory, kept for the process's life.
pub(super) fn string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().strings.get(text) {
        return va;
    }
    let va = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
    if va != 0 {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().strings.insert(text.to_owned(), va);
    va
}

pub const VENDOR: &str = "OTW";
pub const RENDERER: &str = "OTW software rasterizer";
/// Every context's version, core or compatibility: a driver on Windows
/// gives a context of wglCreateContext, or one asked for at 3.0 or below,
/// its newest compatibility profile (#2890).
pub const VERSION: &str = "3.3.0 OTW";
pub const GLSL_VERSION: &str = "3.30 OTW";
pub const WGL_EXTENSIONS: &str = "WGL_EXT_swap_control WGL_ARB_extensions_string WGL_EXT_extensions_string WGL_ARB_create_context WGL_ARB_create_context_profile WGL_ARB_pixel_format WGL_ARB_multisample";

/// The extensions, one string.
pub fn extensions() -> String {
    super::modern::EXTENSIONS.join(" ")
}

/// Functions handed out by wglGetProcAddress (the extensions above).
fn extension_function(name: &str) -> bool {
    matches!(
        name,
        "glBlendEquation" | "glBlendEquationEXT" | "glBlendColor" | "glBlendColorEXT" | "glBlendFuncSeparate"
            | "glDrawRangeElements" | "glActiveTexture" | "glActiveTextureARB" | "glClientActiveTexture"
            | "glClientActiveTextureARB" | "glBindTextureEXT" | "glDrawArraysEXT" | "wglSwapIntervalEXT"
            | "wglGetSwapIntervalEXT" | "wglGetExtensionsStringARB" | "wglGetExtensionsStringEXT"
            | "wglCreateContextAttribsARB" | "wglChoosePixelFormatARB" | "wglGetPixelFormatAttribivARB"
            | "wglGetPixelFormatAttribfvARB"
    ) || super::modern::known(name)
}

/// Perform a call. `raw` holds the arguments as the caller passed them
/// (32-bit stack slots, or x64 arguments).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, raw: &[u64], x64: bool) -> Option<ApiOutcome> {
    let sig = signature(name)?;
    let count = if x64 { sig.len() } else { slots(sig) };
    let args = Args::read(sig, raw, x64, memory);
    if trace() {
        eprintln!("[gl] {name} {:?}", args.0);
    }
    let _timed = frames::trace().then(|| frames::Timed::start(name));
    // A clear left pending is done before anything else sees the window's
    // pixels (#542).
    let class = super::replay::class(name);
    if matches!(class, super::replay::Class::Reads | super::replay::Class::Other) {
        with_current(ctx, memory.current_thread(), |c, _| c.replay_before(class));
    }
    let value = match wgl(ctx, memory, name, &args) {
        Some(value) => value,
        None if name.starts_with("glu") => {
            let values: Vec<f64> = args
                .0
                .iter()
                .map(|v| match v {
                    Value::Int(i) => *i as f64,
                    Value::Float(f) => *f as f64,
                    Value::Double(d) => *d,
                })
                .collect();
            super::glu::call(ctx, memory, name, &values)
        }
        None => gl_call(ctx, memory, name, &args, x64),
    };
    Some(if x64 { ApiOutcome::wide(value, count) } else { ApiOutcome::new(value as u32, count) })
}

/// The OpenGL functions proper.
fn gl_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, x64: bool) -> u64 {
    let thread = memory.current_thread();
    // Follow the window's size before drawing into it.
    if matches!(name, "glClear" | "glViewport") {
        if let Some(size) = current_dc(ctx, thread).and_then(|hdc| window_size(ctx, hdc)) {
            with_current(ctx, thread, |c, _| c.resize(size.0, size.1));
        }
    }
    // The whole colour buffer cleared to the colour the frame shown began
    // with: left pending for the draw (#542).
    if name == "glClear" && with_current(ctx, thread, |c, _| c.replay_clear(a.u(0))) == Some(true) {
        return 0;
    }
    // A proxy target's glTexImage runs at once, never compiled.
    if let Some(value) = super::proxy::call(ctx, memory, thread, name, a) {
        return value;
    }
    if let Some(value) = super::modern::call(ctx, memory, thread, name, a, x64) {
        return value;
    }
    // Commands read from memory first (memory can't be read while the
    // context is borrowed).
    if let Some(cmd) = command(ctx, memory, thread, name, a) {
        with_current(ctx, thread, |c, _| c.command(cmd));
        return 0;
    }
    let value = match name {
        "glGetError" => with_current(ctx, thread, |c, _| c.take_error()).unwrap_or(0) as u64,
        "glGetString" => {
            let extension_list: String;
            let text = match a.u(0) {
                0x1F00 => VENDOR,
                0x1F01 => RENDERER,
                0x1F02 => VERSION,
                0x1F03 => {
                    extension_list = extensions();
                    &extension_list
                }
                0x8B8C => GLSL_VERSION, // GL_SHADING_LANGUAGE_VERSION
                _ => {
                    with_current(ctx, thread, |c, _| c.error_enum());
                    return 0;
                }
            };
            u64::from(string(ctx, memory, text))
        }
        "glIsEnabled" => {
            with_current(ctx, thread, |c, client| {
                let cap = a.u(0);
                let array = match cap {
                    GL_VERTEX_ARRAY => Some(client.vertex.enabled),
                    GL_COLOR_ARRAY => Some(client.color.enabled),
                    GL_SECONDARY_COLOR_ARRAY => Some(client.secondary_color.enabled),
                    GL_TEXTURE_COORD_ARRAY => Some(client.texcoord_array().enabled),
                    GL_NORMAL_ARRAY => Some(client.normal.enabled),
                    GL_FOG_COORD_ARRAY => Some(client.fog.enabled),
                    GL_EDGE_FLAG_ARRAY => Some(client.edge.enabled),
                    gl::GL_MULTISAMPLE => Some(c.multisample_enabled()),
                    _ => None,
                };
                u64::from(array.unwrap_or_else(|| c.is_enabled(cap)))
            })
            .unwrap_or(0)
        }
        "glGetIntegerv" | "glGetFloatv" | "glGetDoublev" | "glGetBooleanv" => {
            let pname = a.u(0);
            let values = with_current(ctx, thread, |c, client| {
                if pname == 0x0B74 {
                    // GL_DEPTH_FUNC: GL_NEVER + its index.
                    return Some(vec![(0x200 + compare_index(c.depth_func)) as f64]);
                }
                get_values(c, client, pname)
            })
            .flatten();
            let Some(values) = values else {
                return 0;
            };
            // (Where the values go, whole: #2226.)
            let out = a.p(1);
            for (i, v) in values.iter().enumerate() {
                let i = i as u64;
                let _ = match name {
                    "glGetIntegerv" if colour_state(pname) => memory.write_u32_at(out + i * 4, colour_to_int(*v) as u32),
                    "glGetIntegerv" => memory.write_u32_at(out + i * 4, *v as i32 as u32),
                    "glGetFloatv" => memory.write_u32_at(out + i * 4, (*v as f32).to_bits()),
                    "glGetDoublev" => memory.write_u64_at(out + i * 8, v.to_bits()),
                    _ => memory.write_bytes_at(out + i, &[u8::from(*v != 0.0)]),
                };
            }
            0
        }
        "glGenTextures" => {
            // (The names' array whole, here and in glDeleteTextures: one
            // above 4 GiB was written and read at its low half, #2226.)
            let (n, out) = (a.u(0), a.p(1));
            let first = with_current(ctx, thread, |_, client| {
                let first = client.next_texture;
                client.next_texture += n;
                first
            })
            .unwrap_or(1);
            for i in 0..n {
                let _ = memory.write_u32_at(out + u64::from(i) * 4, first + i);
            }
            0
        }
        "glDeleteTextures" => {
            let names: Vec<u32> = (0..a.u(0).min(65536)).map(|i| memory.read_u32_at(a.p(1) + u64::from(i) * 4).unwrap_or(0)).collect();
            with_current(ctx, thread, |c, _| c.delete_textures(&names));
            0
        }
        "glIsTexture" => with_current(ctx, thread, |c, _| u64::from(c.textures.contains_key(&a.u(0)))).unwrap_or(0),
        "glAreTexturesResident" => 1,
        "glGenLists" => with_current(ctx, thread, |_, client| {
            let first = client.next_list;
            client.next_list += a.u(0);
            u64::from(first)
        })
        .unwrap_or(0),
        "glNewList" => {
            with_current(ctx, thread, |c, _| c.new_list(a.u(0), a.u(1) == 0x1301));
            0
        }
        "glEndList" => {
            with_current(ctx, thread, |c, _| c.end_list());
            0
        }
        "glDeleteLists" => {
            with_current(ctx, thread, |c, _| {
                for list in a.u(0)..a.u(0).saturating_add(a.u(1)) {
                    c.lists.remove(&list);
                }
            });
            0
        }
        "glIsList" => with_current(ctx, thread, |c, _| u64::from(c.lists.contains_key(&a.u(0)))).unwrap_or(0),
        "glListBase" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::ListBase(a.u(0))));
            0
        }
        "glCallLists" => {
            let (n, kind, at) = (a.u(0), a.u(1), a.p(2));
            let size = match kind {
                GL_BYTE | GL_UNSIGNED_BYTE => 1,
                GL_SHORT | GL_UNSIGNED_SHORT => 2,
                _ => 4,
            };
            let names: Vec<u32> = (0..n.min(65536))
                .map(|i| read_component(memory, at + u64::from(i * size), kind, false) as i64 as u32)
                .collect();
            with_current(ctx, thread, |c, _| c.command(Cmd::CallLists(names)));
            0
        }
        "glEnableClientState" | "glDisableClientState" => {
            let on = name == "glEnableClientState";
            with_current(ctx, thread, |_, client| match a.u(0) {
                GL_VERTEX_ARRAY => client.vertex.enabled = on,
                GL_COLOR_ARRAY => client.color.enabled = on,
                GL_SECONDARY_COLOR_ARRAY => client.secondary_color.enabled = on,
                GL_TEXTURE_COORD_ARRAY => client.texcoord_array().enabled = on,
                GL_NORMAL_ARRAY => client.normal.enabled = on,
                GL_FOG_COORD_ARRAY => client.fog.enabled = on,
                GL_EDGE_FLAG_ARRAY => client.edge.enabled = on,
                _ => {}
            });
            0
        }
        "glClientActiveTexture" | "glClientActiveTextureARB" => {
            let unit = a.u(0).wrapping_sub(0x84C0);
            with_current(ctx, thread, |c, client| {
                if unit < 8 {
                    client.client_active = unit;
                } else if c.error == gl::GL_NO_ERROR {
                    c.error = gl::GL_INVALID_ENUM;
                }
            });
            0
        }
        "glVertexPointer" | "glColorPointer" | "glTexCoordPointer" => {
            with_current(ctx, thread, |c, client| {
                let buffer = c.array_buffer;
                let array = match name {
                    "glVertexPointer" => &mut client.vertex,
                    "glColorPointer" => &mut client.color,
                    _ => client.texcoord_array(),
                };
                // GL_BGRA as a colour size (EXT_vertex_array_bgra).
                array.size = if a.u(0) == 0x80E1 { 4 } else { a.u(0) };
                array.kind = a.u(1);
                array.stride = a.u(2);
                array.pointer = a.p(3);
                array.buffer = buffer;
            });
            0
        }
        "glEdgeFlagPointer" => {
            with_current(ctx, thread, |c, client| {
                client.edge = Array { size: 1, kind: GL_UNSIGNED_BYTE, stride: a.u(0), pointer: a.p(1), buffer: c.array_buffer, ..client.edge };
            });
            0
        }
        "glGetPointerv" => {
            let (pname, out) = (a.u(0), a.p(1));
            let pointer = with_current(ctx, thread, |c, client| pointer_of(c, client, pname)).flatten();
            match pointer {
                Some(p) => {
                    let _ = memory.write_ptr_at(out, p);
                }
                None => {
                    with_current(ctx, thread, |c, _| c.error_enum());
                }
            }
            0
        }
        "glGetMaterialfv" | "glGetMaterialiv" | "glGetLightfv" | "glGetLightiv" | "glGetTexEnvfv" | "glGetTexEnviv"
        | "glGetTexGendv" | "glGetTexGenfv" | "glGetTexGeniv" | "glGetTexParameterfv" | "glGetTexParameteriv" => {
            let (object, pname, out) = (a.u(0), a.u(1), a.p(2));
            let values = with_current(ctx, thread, |c, _| {
                let values = match name {
                    "glGetMaterialfv" | "glGetMaterialiv" => c.material_values(object, pname),
                    "glGetLightfv" | "glGetLightiv" => c.light_values(object, pname),
                    "glGetTexEnvfv" | "glGetTexEnviv" => c.tex_env_values(object, pname),
                    "glGetTexParameterfv" | "glGetTexParameteriv" => c.tex_parameter_values(object, pname),
                    _ => c.tex_gen_values(object, pname),
                };
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            // Colours as integers: [-1, 1] onto the whole range.
            let colour = matches!(pname, gl::GL_AMBIENT | gl::GL_DIFFUSE | gl::GL_SPECULAR | gl::GL_EMISSION | gl::GL_TEXTURE_BORDER_COLOR)
                || (pname == gl::GL_TEXTURE_ENV_COLOR && name.starts_with("glGetTexEnv"));
            let values: Vec<f64> = values.unwrap_or_default().into_iter().map(f64::from).collect();
            write_values(memory, out, &values, value_kind(name), colour);
            0
        }
        "glGetMapdv" | "glGetMapfv" | "glGetMapiv" => {
            let (target, query, out) = (a.u(0), a.u(1), a.p(2));
            let values = with_current(ctx, thread, |c, _| {
                let values = c.map_values(target, query);
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            write_values(memory, out, &values.unwrap_or_default(), value_kind(name), false);
            0
        }
        "glGetPolygonStipple" => {
            // Packed as glReadPixels of a 32 x 32 GL_COLOR_INDEX
            // GL_BITMAP (section 6.1.5): the pack modes, and the pixel
            // pack buffer (no alignment rule for bitmaps).
            use super::packing::{Pack, GL_BITMAP, GL_COLOR_INDEX};
            let out = a.p(0);
            let got = with_current(ctx, thread, |c, client| {
                let store = client.pack;
                let span = Pack { store: &store, size: [32, 32, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false }.span();
                match pack_buffer(c, out, span, GL_BITMAP) {
                    Ok(buffer) => Some((c.polygon_stipple_bytes(), store, buffer, span)),
                    Err(error) => {
                        c.set_error(error);
                        None
                    }
                }
            })
            .flatten();
            if let Some((rows, store, buffer, span)) = got {
                let bits = (0..32 * 32).map(|i| i64::from(rows[i / 8] & (0x80 >> (i % 8)) != 0));
                let pack = Pack { store: &store, size: [32, 32, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false };
                write_packed(ctx, memory, thread, out, buffer, span, |bytes| pack.indices(bytes, bits));
            }
            0
        }
        "glGetClipPlane" => {
            let (plane, out) = (a.u(0), a.p(1));
            let equation = with_current(ctx, thread, |c, _| {
                let i = plane.wrapping_sub(super::clip::GL_CLIP_PLANE0) as usize;
                if i < super::clip::MAX_CLIP_PLANES {
                    Some(c.clip_planes[i])
                } else {
                    c.error_enum();
                    None
                }
            })
            .flatten();
            if let Some(e) = equation {
                for (i, v) in e.iter().enumerate() {
                    let _ = memory.write_u64_at(out + i as u64 * 8, f64::from(*v).to_bits());
                }
            }
            0
        }
        "glNormalPointer" => {
            with_current(ctx, thread, |c, client| {
                client.normal.size = 3;
                client.normal.kind = a.u(0);
                client.normal.stride = a.u(1);
                client.normal.pointer = a.p(2);
                client.normal.buffer = c.array_buffer;
            });
            0
        }
        "glInterleavedArrays" => {
            interleaved(ctx, thread, a.u(0), a.u(1), a.p(2));
            0
        }
        "glPixelStorei" | "glPixelStoref" => {
            let (pname, value) = (a.u(0), a.d(1));
            // Each unpack mode is its pack twin on the other side
            // (tables 3.1 and 4.5).
            with_current(ctx, thread, |c, client| match super::packing::store_mode(pname) {
                None => c.set_error(gl::GL_INVALID_ENUM),
                Some((unpack, name)) => {
                    let store = if unpack { &mut client.unpack } else { &mut client.pack };
                    if let Err(error) = store.set_pack(name, value) {
                        c.set_error(error);
                    }
                }
            });
            0
        }
        "glReadPixels" => {
            read_pixels(ctx, memory, thread, a);
            0
        }
        "glGetTexImage" => {
            get_tex_image(ctx, memory, thread, a);
            0
        }
        // Compiled into display lists (#252), unlike the client pair.
        "glPushAttrib" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::PushAttrib(a.u(0))));
            0
        }
        "glPopAttrib" => {
            with_current(ctx, thread, |c, _| c.command(Cmd::PopAttrib));
            0
        }
        "glPushClientAttrib" => {
            let mask = a.u(0);
            with_current(ctx, thread, |c, client| {
                if client.client_attribs.len() >= super::attrib::MAX_ATTRIB_DEPTH {
                    return c.set_error(gl::GL_STACK_OVERFLOW);
                }
                let saved = Box::new(client.client_state());
                client.client_attribs.push((mask, saved, c.array_buffer));
            });
            0
        }
        "glPopClientAttrib" => {
            with_current(ctx, thread, |c, client| match client.client_attribs.pop() {
                Some((mask, saved, array_buffer)) => {
                    if mask & super::attrib::GL_CLIENT_VERTEX_ARRAY_BIT != 0 {
                        client.vertex = saved.vertex;
                        client.color = saved.color;
                        client.secondary_color = saved.secondary_color;
                        client.texcoord = saved.texcoord;
                        client.normal = saved.normal;
                        client.fog = saved.fog;
                        client.edge = saved.edge;
                        client.multi = saved.multi;
                        client.client_active = saved.client_active;
                        c.array_buffer = array_buffer;
                    }
                    if mask & super::attrib::GL_CLIENT_PIXEL_STORE_BIT != 0 {
                        client.unpack = saved.unpack;
                        client.pack = saved.pack;
                    }
                }
                None => c.set_error(gl::GL_STACK_UNDERFLOW),
            });
            0
        }
        "glFlush" | "glFinish" => {
            let single = with_current(ctx, thread, |_, client| client.single_buffered).unwrap_or(false);
            if single {
                if let Some(hdc) = current_dc(ctx, thread) {
                    present(ctx, memory, hdc, thread);
                }
            }
            0
        }
        "glRenderMode" => {
            let leave = with_current(ctx, thread, |c, _| c.render_mode(a.u(0)));
            let Some(leave) = leave else { return 0 };
            if let Some((at, bytes)) = leave.write.filter(|(at, b)| *at != 0 && !b.is_empty()) {
                let _ = memory.write_bytes_at(at, &bytes);
            }
            leave.value as u32 as u64
        }
        "glGetTexLevelParameteriv" | "glGetTexLevelParameterfv" => {
            let (target, level, pname, out) = (a.u(0), a.i(1), a.u(2), a.p(3));
            let v = with_current(ctx, thread, |c, _| {
                let level = match super::proxy::check_level_query(target, level) {
                    Ok(level) => level as usize,
                    Err(error) => {
                        c.set_error(error);
                        return None;
                    }
                };
                let t = c.textures.get(&c.bound_to(target));
                // A level with no image reads as the initial state:
                // no size, internal format 1, no components.
                let image = t.and_then(|t| t.level_image(level));
                let (samples, fixed) = t.map_or((0, true), |t| (t.samples, t.fixed_samples));
                let face = target.wrapping_sub(super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X) < 6;
                Some(match pname {
                    0x1000 => image.map_or(0, |i| i.width),  // GL_TEXTURE_WIDTH
                    0x1001 => image.map_or(0, |i| i.height), // GL_TEXTURE_HEIGHT
                    0x8071 => image.map_or(0, |i| if face { 1 } else { i.layers }), // GL_TEXTURE_DEPTH
                    0x1003 => image.map_or(1, |i| i.internal), // GL_TEXTURE_INTERNAL_FORMAT
                    0x1005 => image.map_or(0, |i| i.border), // GL_TEXTURE_BORDER
                    0x9106 => samples,                       // GL_TEXTURE_SAMPLES
                    0x9107 => u32::from(fixed),              // GL_TEXTURE_FIXED_SAMPLE_LOCATIONS
                    // GL_TEXTURE_COMPRESSED, and GL_TEXTURE_COMPRESSED_IMAGE_SIZE
                    // (GL_INVALID_OPERATION for an image not compressed).
                    0x86A1 => u32::from(image.is_some_and(|i| super::proxy::compressed_block_bytes(i.internal).is_some())),
                    0x86A0 => {
                        let size = image.and_then(|i| super::proxy::compressed_image_size(i.internal, i.width, i.height, if face { 1 } else { i.layers }));
                        let Some(size) = size else {
                            c.set_error(super::context::GL_INVALID_OPERATION);
                            return None;
                        };
                        size
                    }
                    _ => match super::proxy::component_size(image.map_or(0, |i| i.internal), pname) {
                        Some(bits) => bits * u32::from(image.is_some_and(|i| i.width != 0 && i.height != 0)),
                        None => {
                            c.error_enum();
                            return None;
                        }
                    },
                })
            })
            .flatten();
            if let Some(v) = v {
                let bits = if name.ends_with("fv") { (v as f32).to_bits() } else { v };
                let _ = memory.write_u32_at(out, bits);
            }
            0
        }
        "glGetPixelMapfv" | "glGetPixelMapuiv" | "glGetPixelMapusv" => {
            let (map, out) = (a.u(0), a.p(1));
            let values = with_current(ctx, thread, |c, _| {
                let values = c.pixel_maps.get(map).map(<[f32]>::to_vec);
                if values.is_none() {
                    c.error_enum();
                }
                values
            })
            .flatten();
            let color = super::pixels::is_color_map(map);
            // Into the pixel pack buffer when one is bound, `out` an
            // offset (the pixel storage modes do not apply).
            let width = if name == "glGetPixelMapusv" { 2 } else { 4 };
            let buffer = match values.as_ref() {
                Some(v) => with_current(ctx, thread, |c, _| match pack_buffer(c, out, v.len() * width, if width == 2 { GL_UNSIGNED_SHORT } else { GL_FLOAT }) {
                    Ok(buffer) => Some(buffer),
                    Err(error) => {
                        c.set_error(error);
                        None
                    }
                })
                .flatten(),
                None => None,
            };
            if let (Some(values), Some(buffer)) = (values, buffer) {
                let bytes: Vec<u8> = values
                    .iter()
                    .flat_map(|&v| match name {
                        "glGetPixelMapfv" => v.to_le_bytes().to_vec(),
                        "glGetPixelMapuiv" => {
                            let w = if color { (f64::from(v) * 4_294_967_295.0).round() as u32 } else { v.round().max(0.0) as u32 };
                            w.to_le_bytes().to_vec()
                        }
                        _ => {
                            let w = if color { (v * 65535.0).round() as u16 } else { v.round().clamp(0.0, 65535.0) as u16 };
                            w.to_le_bytes().to_vec()
                        }
                    })
                    .collect();
                write_packed(ctx, memory, thread, out, buffer, bytes.len(), |slot| slot.copy_from_slice(&bytes));
            }
            0
        }
        "glSelectBuffer" => {
            with_current(ctx, thread, |c, _| c.select_buffer(a.i(0), a.p(1)));
            0
        }
        "glFeedbackBuffer" => {
            with_current(ctx, thread, |c, _| c.feedback_buffer(a.i(0), a.u(1), a.p(2)));
            0
        }
        _ => {
            if trace() {
                eprintln!("[gl] {name}: no effect");
            }
            0
        }
    };
    value
}

/// The command a call makes, reading what it points to.
fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, name: &str, a: &Args) -> Option<Cmd> {
    if let Some((family, rest)) = family_of(name) {
        let pointer = rest.ends_with('v');
        let count = rest.chars().next()?.to_digit(10)? as usize;
        let kind = suffix_kind(name);
        let normalize = matches!(family, "glColor" | "glNormal") && !matches!(kind, GL_FLOAT | GL_DOUBLE);
        if family == "glRect" {
            let v: Vec<f32> = if pointer {
                let mut v = read_values(memory, a.p(0), kind, 2, false);
                v.extend(read_values(memory, a.p(1), kind, 2, false));
                v
            } else {
                (0..4).map(|i| a.f(i)).collect()
            };
            let corner = |x: f32, y: f32| {
                let mut vertex = with_current(ctx, thread, |c, _| c.current).unwrap_or(GlVertex {
                    position: [0.0; 4],
                    color: [1.0; 4],
                    secondary: [0.0; 3],
                    texcoord: [0.0, 0.0, 0.0, 1.0],
                    normal: [0.0, 0.0, 1.0],
                    multi: [gl::NO_TEXCOORD; 7],
                    fog: 0.0,
                    edge: true,
                });
                vertex.position = [x, y, 0.0, 1.0];
                vertex
            };
            return Some(Cmd::Draw(gl::GL_POLYGON, vec![corner(v[0], v[1]), corner(v[2], v[1]), corner(v[2], v[3]), corner(v[0], v[3])]));
        }
        let values: Vec<f32> = if pointer {
            read_values(memory, a.p(0), kind, count, normalize)
        } else if normalize {
            (0..count).map(|i| normalize_int(a.u(i), kind)).collect()
        } else if matches!(kind, GL_FLOAT | GL_DOUBLE) {
            (0..count).map(|i| a.f(i)).collect()
        } else {
            (0..count).map(|i| int_value(a.u(i), kind)).collect()
        };
        let get = |i: usize, default: f32| values.get(i).copied().unwrap_or(default);
        return Some(match family {
            "glVertex" => Cmd::Vertex([get(0, 0.0), get(1, 0.0), if count > 2 { get(2, 0.0) } else { 0.0 }, if count > 3 { get(3, 1.0) } else { 1.0 }]),
            "glColor" => Cmd::Color([get(0, 0.0), get(1, 0.0), get(2, 0.0), if count > 3 { get(3, 1.0) } else { 1.0 }]),
            "glTexCoord" => Cmd::TexCoord([
                get(0, 0.0),
                if count > 1 { get(1, 0.0) } else { 0.0 },
                if count > 2 { get(2, 0.0) } else { 0.0 },
                if count > 3 { get(3, 1.0) } else { 1.0 },
            ]),
            "glNormal" => Cmd::Normal([get(0, 0.0), get(1, 0.0), get(2, 1.0)]),
            "glRasterPos" => Cmd::RasterPos([get(0, 0.0), get(1, 0.0), if count > 2 { get(2, 0.0) } else { 0.0 }, if count > 3 { get(3, 1.0) } else { 1.0 }]),
            // glEvalCoord.
            _ => Cmd::EvalCoord(get(0, 0.0), (count > 1).then(|| get(1, 0.0))),
        });
    }
    Some(match name {
        "glEnable" => Cmd::Enable(a.u(0), true),
        "glDisable" => Cmd::Enable(a.u(0), false),
        "glClearColor" => Cmd::ClearColor([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glClearDepth" => Cmd::ClearDepth(a.f(0)),
        "glClearStencil" => Cmd::ClearStencil(a.u(0)),
        "glClear" => Cmd::Clear(a.u(0)),
        "glViewport" => Cmd::Viewport([a.i(0), a.i(1), a.i(2), a.i(3)]),
        "glScissor" => Cmd::Scissor([a.i(0), a.i(1), a.i(2), a.i(3)]),
        "glDepthRange" => Cmd::DepthRange(a.f(0), a.f(1)),
        "glMatrixMode" => Cmd::MatrixMode(a.u(0)),
        "glLoadIdentity" => Cmd::LoadIdentity,
        "glLoadMatrixf" | "glLoadMatrixd" => Cmd::LoadMatrix(matrix_at(memory, a.p(0), name.ends_with('d'))),
        "glMultMatrixf" | "glMultMatrixd" => Cmd::MultMatrix(matrix_at(memory, a.p(0), name.ends_with('d'))),
        "glPushMatrix" => Cmd::PushMatrix,
        "glPopMatrix" => Cmd::PopMatrix,
        "glRotatef" | "glRotated" => Cmd::MultMatrix(gl::rotate(a.f(0), a.f(1), a.f(2), a.f(3))),
        "glTranslatef" | "glTranslated" => Cmd::MultMatrix(gl::translate(a.f(0), a.f(1), a.f(2))),
        "glScalef" | "glScaled" => Cmd::MultMatrix(gl::scale(a.f(0), a.f(1), a.f(2))),
        "glFrustum" => Cmd::MultMatrix(gl::frustum(a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.d(5))),
        "glOrtho" => Cmd::MultMatrix(gl::ortho(a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.d(5))),
        "glBegin" => Cmd::Begin(a.u(0)),
        "glEnd" => Cmd::End,
        "glDepthFunc" => Cmd::DepthFunc(a.u(0)),
        "glDepthMask" => Cmd::DepthMask(a.u(0) & 0xFF != 0),
        "glColorMask" => Cmd::ColorMask([a.u(0) & 0xFF != 0, a.u(1) & 0xFF != 0, a.u(2) & 0xFF != 0, a.u(3) & 0xFF != 0]),
        "glBlendFunc" => Cmd::BlendFunc(a.u(0), a.u(1), a.u(0), a.u(1)),
        "glBlendFuncSeparate" => Cmd::BlendFunc(a.u(0), a.u(1), a.u(2), a.u(3)),
        "glBlendEquation" | "glBlendEquationEXT" => Cmd::BlendEquation(a.u(0)),
        "glBlendColor" | "glBlendColorEXT" => Cmd::BlendColor([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glCullFace" => Cmd::CullFace(a.u(0)),
        "glFrontFace" => Cmd::FrontFace(a.u(0)),
        "glShadeModel" => Cmd::ShadeModel(a.u(0)),
        "glAlphaFunc" => Cmd::AlphaFunc(a.u(0), a.f(1)),
        "glPolygonMode" => Cmd::PolygonMode(a.u(0), a.u(1)),
        "glPointSize" => Cmd::PointSize(a.f(0)),
        "glLineWidth" => Cmd::LineWidth(a.f(0)),
        "glBindTexture" | "glBindTextureEXT" if a.u(0) == gl::GL_TEXTURE_2D => Cmd::BindTexture(a.u(1)),
        "glBindTexture" | "glBindTextureEXT" => Cmd::BindTextureTo(a.u(0), a.u(1)),
        "glTexParameteri" | "glTexParameterf" if a.u(0) == gl::GL_TEXTURE_2D => Cmd::TexParameter(a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexParameteri" | "glTexParameterf" => Cmd::TexParameterOf(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexParameteriv" | "glTexParameterfv" => {
            let float = name.ends_with("fv");
            let n = param_count(a.u(1));
            // An integer border colour maps the whole range onto [-1, 1].
            let colour = !float && a.u(1) == gl::GL_TEXTURE_BORDER_COLOR;
            let v = read_values(memory, a.p(2), if float { GL_FLOAT } else { GL_INT }, n, colour);
            let mut out = [0.0; 4];
            out[..n].copy_from_slice(&v);
            if a.u(0) == gl::GL_TEXTURE_2D {
                Cmd::TexParameter(a.u(1), out)
            } else {
                Cmd::TexParameterOf(a.u(0), a.u(1), out)
            }
        }
        "glTexEnvi" | "glTexEnvf" => Cmd::TexEnv(a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexEnviv" | "glTexEnvfv" => Cmd::TexEnv(a.u(1), vector(memory, a.p(2), a.u(1), name.ends_with("fv"))),
        "glTexImage2D" | "glTexImage1D" => {
            let two = name == "glTexImage2D";
            let (target, level, internal, width) = (a.u(0), a.u(1), a.u(2), a.u(3));
            let (height, border, format, kind, pixels) = if two { (a.u(4), a.i(5), a.u(6), a.u(7), a.p(8)) } else { (1, a.i(4), a.u(5), a.u(6), a.p(7)) };
            // An image past GL_MAX_TEXTURE_SIZE, a negative size, a bad
            // level or border: an error, nothing uploaded (section 3.8.1).
            if let Some(error) = super::proxy::tex_image_error(if two { 2 } else { 1 }, target, level as i32, [width as i32, height as i32, 1], border) {
                return Some(Cmd::Error(error));
            }
            // A bordered image keeps its border apart (`borders`); a
            // depth one keeps its depth as floats.
            let plain = target == gl::GL_TEXTURE_2D
                && border == 0
                && !super::textures::is_float_format(internal)
                && !super::textures::is_integer_format(internal)
                && !super::packing::is_depth(internal)
                && !matches!(format, super::packing::GL_DEPTH_COMPONENT | super::packing::GL_DEPTH_STENCIL);
            let image = if plain {
                let store = unpack_store(ctx, thread);
                let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
                match unpack_texels(ctx, memory, thread, pixels, &unpack, internal, false) {
                    Ok(texels) => Cmd::TexImage(level, width, height, texels),
                    Err(error) => return Some(Cmd::Error(error)),
                }
            } else {
                match tex_upload(ctx, memory, thread, target, level, internal, [width, height, 1], None, format, kind, pixels) {
                    Cmd::Error(error) => return Some(Cmd::Error(error)),
                    cmd => with_border(cmd, border as u32),
                }
            };
            // The image, then its internal format and border.
            with_current(ctx, thread, |c, _| c.command(image));
            Cmd::TexLevelFormat(target, level, internal, border as u32)
        }
        "glTexSubImage2D" if a.u(0) != gl::GL_TEXTURE_2D || bound_keeps_floats(ctx, thread) || matches!(a.u(6), super::packing::GL_DEPTH_COMPONENT | super::packing::GL_DEPTH_STENCIL) => {
            let (target, level, x, y, width, height, format, kind, pixels) = (a.u(0), a.u(1), a.i(2), a.i(3), a.u(4), a.u(5), a.u(6), a.u(7), a.p(8));
            tex_upload(ctx, memory, thread, target, level, 0, [width.min(8192), height.min(8192), 1], Some([x, y, 0]), format, kind, pixels)
        }
        "glTexSubImage1D" => {
            // (target, level, xoffset, width, format, type, pixels).
            let (target, level, x, width, format, kind, pixels) = (a.u(0), a.u(1), a.i(2), a.u(3), a.u(4), a.u(5), a.p(6));
            tex_upload(ctx, memory, thread, target, level, 0, [width.min(8192), 1, 1], Some([x, 0, 0]), format, kind, pixels)
        }
        "glTexSubImage2D" => {
            let (level, x, y, width, height, format, kind, pixels) = (a.u(1), a.i(2), a.i(3), a.u(4), a.u(5), a.u(6), a.u(7), a.p(8));
            let store = unpack_store(ctx, thread);
            let (width, height) = (width.min(8192), height.min(8192));
            let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
            match unpack_texels(ctx, memory, thread, pixels, &unpack, 0x1908, true) {
                Ok(texels) => {
                    if frames::trace() {
                        frames::uploaded(&texels);
                    }
                    Cmd::TexSubImage(level, x, y, width, height, texels)
                }
                Err(error) => Cmd::Error(error),
            }
        }
        "glFogf" | "glFogi" => Cmd::Fog(a.u(0), [a.f(1), 0.0, 0.0, 0.0]),
        "glFogfv" | "glFogiv" => Cmd::Fog(a.u(0), vector(memory, a.p(1), a.u(0), name.ends_with("fv"))),
        "glTexGeni" | "glTexGenf" | "glTexGend" => Cmd::TexGen(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glTexGeniv" | "glTexGenfv" | "glTexGendv" => {
            let kind = match name {
                "glTexGendv" => GL_DOUBLE,
                "glTexGenfv" => GL_FLOAT,
                _ => GL_INT,
            };
            let n = if matches!(a.u(1), 0x2501 | 0x2502) { 4 } else { 1 };
            let v = read_values(memory, a.p(2), kind, n, false);
            let mut out = [0.0; 4];
            out[..n].copy_from_slice(&v);
            Cmd::TexGen(a.u(0), a.u(1), out)
        }
        "glStencilFunc" => Cmd::StencilFunc(0x0408, a.u(0), a.i(1), a.u(2)),
        "glStencilOp" => Cmd::StencilOp(0x0408, a.u(0), a.u(1), a.u(2)),
        "glStencilMask" => Cmd::StencilMask(0x0408, a.u(0)),
        "glLogicOp" => Cmd::LogicOp(a.u(0)),
        "glLineStipple" => Cmd::LineStipple(a.u(0), a.u(1) as u16),
        "glPolygonStipple" => {
            // Unpacked as glDrawPixels of a 32 x 32 GL_COLOR_INDEX
            // GL_BITMAP (section 3.5.6), so under the unpack modes and
            // from a pixel buffer: 32 rows of 32 bits, bottom first, the
            // leftmost pixel the most significant bit of each row's
            // first byte once unpacked.
            let store = unpack_store(ctx, thread);
            let unpack = super::packing::Unpack { store: &store, size: [32, 32, 1], format: super::packing::GL_COLOR_INDEX, kind: super::packing::GL_BITMAP, three_d: false };
            let bytes = match unpack_raw(ctx, memory, thread, a.p(0), unpack.span(), None) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            let bits = if bytes.is_empty() { vec![0xFF; 128] } else { unpack.bitmap_rows(&bytes) };
            let rows = (0..32).map(|r| u32::from_be_bytes(core::array::from_fn(|i| bits[r * 4 + i]))).collect();
            Cmd::PolygonStipple(rows)
        }
        "glMap1d" | "glMap1f" | "glMap2d" | "glMap2f" => {
            let double = name.ends_with('d');
            let target = a.u(0);
            // (u1, u2, stride, order), and a 2D map's (v1, v2, stride,
            // order) after them; then the points.
            let u = (a.d(1), a.d(2), a.i(3), a.i(4));
            let (v, points) = if name.starts_with("glMap2") { (Some((a.d(5), a.d(6), a.i(7), a.i(8))), a.p(9)) } else { (None, a.p(5)) };
            Cmd::Map(target, read_map(memory, target, u, v, points, double))
        }
        "glAccum" => Cmd::Accum(a.u(0), a.f(1)),
        "glClearAccum" => Cmd::ClearAccum([a.f(0), a.f(1), a.f(2), a.f(3)]),
        "glPixelZoom" => Cmd::PixelZoom(a.f(0), a.f(1)),
        "glPixelTransferf" | "glPixelTransferi" => Cmd::PixelTransfer(a.u(0), a.f(1)),
        "glPixelMapfv" | "glPixelMapuiv" | "glPixelMapusv" => {
            let (map, size, at) = (a.u(0), a.i(1), a.p(2));
            // One past the largest table, so a size too large is an error.
            let n = size.clamp(0, super::pixels::MAX_PIXEL_MAP as i32 + 1) as usize;
            let color = super::pixels::is_color_map(map);
            let width = if name == "glPixelMapusv" { 2 } else { 4 };
            // From the pixel unpack buffer when one is bound, `at` an
            // offset (the pixel storage modes do not apply).
            let bytes = match unpack_raw(ctx, memory, thread, at, n * width, Some(width)) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            let values: Vec<f32> = bytes
                .chunks_exact(width)
                .map(|b| match name {
                    "glPixelMapfv" => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    "glPixelMapuiv" => {
                        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        if color { (f64::from(v) / 4_294_967_295.0) as f32 } else { v as f32 }
                    }
                    _ => {
                        let v = u16::from_le_bytes([b[0], b[1]]);
                        if color { f32::from(v) / 65535.0 } else { f32::from(v) }
                    }
                })
                .collect();
            Cmd::PixelMap(map, values)
        }
        "glCopyPixels" => {
            if a.i(2) < 0 || a.i(3) < 0 {
                return Some(Cmd::Error(gl::GL_INVALID_VALUE));
            }
            // (A copy is no larger than a texture may be: 8192 x 8192 was
            // 64 Mi pixels made several times over, #351.)
            Cmd::CopyPixels(a.i(0), a.i(1), a.u(2).min(super::proxy::MAX_TEXTURE_SIZE), a.u(3).min(super::proxy::MAX_TEXTURE_SIZE), a.u(4))
        }
        "glDrawBuffer" => Cmd::DrawBuffers(vec![a.u(0)]),
        "glReadBuffer" => Cmd::ReadBuffer(a.u(0)),
        "glLightf" | "glLighti" => Cmd::Light(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glLightfv" | "glLightiv" => Cmd::Light(a.u(0), a.u(1), vector(memory, a.p(2), a.u(1), name.ends_with("fv"))),
        "glMaterialf" | "glMateriali" => Cmd::Material(a.u(0), a.u(1), [a.f(2), 0.0, 0.0, 0.0]),
        "glMaterialfv" | "glMaterialiv" => Cmd::Material(a.u(0), a.u(1), vector(memory, a.p(2), a.u(1), name.ends_with("fv"))),
        "glLightModelf" | "glLightModeli" => Cmd::LightModel(a.u(0), [a.f(1), 0.0, 0.0, 0.0]),
        "glLightModelfv" | "glLightModeliv" => Cmd::LightModel(a.u(0), vector(memory, a.p(1), a.u(0), name.ends_with("fv"))),
        "glColorMaterial" => Cmd::ColorMaterial(a.u(0), a.u(1)),
        "glCallList" => Cmd::CallList(a.u(0)),
        "glDrawArrays" | "glDrawArraysEXT" if modern_draw(ctx, thread) => {
            super::modern::draw(ctx, memory, thread, a.u(0), super::modern::Indices::Range(a.u(1), a.u(2)), 1, 0)
        }
        "glDrawElements" | "glDrawRangeElements" if modern_draw(ctx, thread) => {
            let (mode, count, kind, at) = if name == "glDrawElements" { (a.u(0), a.u(1), a.u(2), a.p(3)) } else { (a.u(0), a.u(3), a.u(4), a.p(5)) };
            super::modern::draw(ctx, memory, thread, mode, super::modern::Indices::Elements(count, kind, at), 1, 0)
        }
        "glDrawArrays" | "glDrawArraysEXT" => {
            let (mode, first, count) = (a.u(0), a.u(1), a.u(2));
            let vertices = with_current_vertices(ctx, memory, thread, (first..first.saturating_add(count.min(1 << 20))).collect());
            Cmd::Draw(mode, vertices)
        }
        "glDrawElements" | "glDrawRangeElements" => {
            let (mode, count, kind, at) = if name == "glDrawElements" { (a.u(0), a.u(1), a.u(2), a.p(3)) } else { (a.u(0), a.u(3), a.u(4), a.p(5)) };
            let size = type_size(kind);
            let indices: Vec<u32> = (0..count.min(1 << 20)).map(|i| read_component(memory, at + u64::from(i * size), kind, false) as u32).collect();
            let vertices = with_current_vertices(ctx, memory, thread, indices);
            Cmd::Draw(mode, vertices)
        }
        "glArrayElement" => {
            let vertices = with_current_vertices(ctx, memory, thread, vec![a.u(0)]);
            match vertices.first() {
                Some(v) => {
                    // Its attributes become current, then the vertex.
                    let v = *v;
                    with_current(ctx, thread, |c, _| {
                        c.command(Cmd::Color(v.color));
                        c.command(Cmd::SecondaryColor(v.secondary));
                        c.command(Cmd::FogCoord(v.fog));
                        c.command(Cmd::TexCoord(v.texcoord));
                        c.command(Cmd::Normal(v.normal));
                        c.command(Cmd::EdgeFlag(v.edge));
                    });
                    Cmd::Vertex(v.position)
                }
                None => Cmd::Nop,
            }
        }
        "glActiveTexture" | "glActiveTextureARB" => Cmd::ActiveTexture(a.u(0)),
        "glDrawPixels" => {
            use super::packing::{self, GL_DEPTH_COMPONENT, GL_DEPTH_STENCIL};
            if a.i(0) < 0 || a.i(1) < 0 {
                return Some(Cmd::Error(gl::GL_INVALID_VALUE));
            }
            let (width, height, format, kind, pixels) = (a.u(0).min(8192), a.u(1).min(8192), a.u(2), a.u(3), a.p(4));
            if let Err(error) = packing::check(format, kind) {
                return Some(Cmd::Error(error));
            }
            let store = unpack_store(ctx, thread);
            let unpack = packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
            // Depth, and GL 3.0's depth with stencil (#327): the values
            // themselves, not grey colours.
            let (plain, _) = packing::plain(format);
            if matches!(plain, GL_DEPTH_COMPONENT | GL_DEPTH_STENCIL) {
                let bytes = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
                    Ok(Some(bytes)) => bytes,
                    Ok(None) => return Some(Cmd::Nop),
                    Err(error) => return Some(Cmd::Error(error)),
                };
                if plain == GL_DEPTH_STENCIL {
                    let pairs = unpack.depth_stencil(&bytes);
                    let depths = pairs.iter().map(|p| p.0).collect();
                    return Some(Cmd::DrawDepth(width, height, depths, Some(pairs.iter().map(|p| i64::from(p.1)).collect())));
                }
                let depths = super::textures::decode_floats(&bytes, &unpack.layout(), [width, height, 1], format, kind, false).into_iter().map(|f| f[0]).collect();
                return Some(Cmd::DrawDepth(width, height, depths, None));
            }
            if matches!(format, super::pixels::GL_COLOR_INDEX | super::pixels::GL_STENCIL_INDEX) {
                let indices = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
                    Ok(bytes) => unpack.indices(bytes.as_deref().unwrap_or(&[])),
                    Err(error) => return Some(Cmd::Error(error)),
                };
                return Some(Cmd::DrawIndices(format == super::pixels::GL_STENCIL_INDEX, width, height, indices));
            }
            match unpack_texels(ctx, memory, thread, pixels, &unpack, 0x1908, false) {
                Ok(texels) => Cmd::DrawPixels(width, height, texels),
                Err(error) => Cmd::Error(error),
            }
        }
        "glBitmap" => {
            let (width, height, pointer) = (a.u(0).min(4096), a.u(1).min(4096), a.p(6));
            // Unpacked as glDrawPixels of GL_COLOR_INDEX GL_BITMAP
            // (section 3.7): every unpack mode, GL_UNPACK_LSB_FIRST
            // too, and a pixel buffer's offset.
            let store = unpack_store(ctx, thread);
            let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format: super::packing::GL_COLOR_INDEX, kind: super::packing::GL_BITMAP, three_d: false };
            let bits = match unpack_raw(ctx, memory, thread, pointer, unpack.span(), None) {
                Ok(Some(bytes)) => unpack.bitmap_rows(&bytes),
                Ok(None) => Vec::new(),
                Err(error) => return Some(Cmd::Error(error)),
            };
            Cmd::Bitmap(super::pixels::Bitmap { width, height, origin: (a.f(2), a.f(3)), advance: (a.f(4), a.f(5)), bits })
        }
        "glPolygonOffset" => Cmd::PolygonOffset(a.f(0), a.f(1)),
        "glCopyTexImage2D" | "glCopyTexSubImage2D" => {
            // (target, level, internal, x, y, w, h, border) and
            // (target, level, xoffset, yoffset, x, y, w, h).
            let whole = name == "glCopyTexImage2D";
            let (level, x0, y0, x, y, w, h) = if whole {
                (a.u(1), 0, 0, a.i(3), a.i(4), a.u(5), a.u(6))
            } else {
                (a.u(1), a.i(2), a.i(3), a.i(4), a.i(5), a.u(6), a.u(7))
            };
            let target = a.u(0);
            // A whole image's checks are glTexImage2D's (section 3.8.2).
            let border = a.i(7);
            if whole {
                if let Some(error) = super::proxy::tex_image_error(2, target, level as i32, [w as i32, h as i32, 1], border) {
                    return Some(Cmd::Error(error));
                }
            }
            let copy_border = if whole { border as u32 } else { 0 };
            with_current(ctx, thread, |c, _| {
                // A bordered image, or a part of a bordered level, goes
                // where its border is kept (`borders`).
                let bordered = copy_border != 0 || (!whole && c.textures.get(&c.bound_texture).is_some_and(|t| t.border_of(level as usize) > 0));
                // A depth texture's copy is of depth (`copy_to_target`).
                let depth = if whole { super::packing::is_depth(a.u(2)) } else { c.textures.get(&c.bound_texture).is_some_and(|t| super::packing::is_depth(t.internal)) };
                if target == gl::GL_TEXTURE_2D && !bordered && !depth {
                    c.copy_to_texture(level, x0, y0, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), h.min(super::proxy::MAX_TEXTURE_SIZE), whole)
                } else {
                    // A cube map's face, a rectangle, a 1D array's layers.
                    let (internal, offset) = if whole { (Some(a.u(2)), None) } else { (None, Some([x0, y0, 0])) };
                    c.copy_to_target(target, level, internal, offset, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), h.min(super::proxy::MAX_TEXTURE_SIZE), copy_border)
                }
            });
            // The image, then its internal format and border.
            if whole {
                Cmd::TexLevelFormat(target, level, a.u(2), border as u32)
            } else {
                Cmd::Nop
            }
        }
        "glCopyTexImage1D" | "glCopyTexSubImage1D" => {
            // (target, level, internal, x, y, width, border) and
            // (target, level, xoffset, x, y, width): a row of the read
            // framebuffer.
            let (target, level) = (a.u(0), a.u(1));
            let (internal, offset, x, y, w, border) = if name == "glCopyTexImage1D" {
                (Some(a.u(2)), None, a.i(3), a.i(4), a.u(5), a.u(6))
            } else {
                (None, Some([a.i(2), 0, 0]), a.i(3), a.i(4), a.u(5), 0)
            };
            with_current(ctx, thread, |c, _| {
                if target != super::textures::GL_TEXTURE_1D {
                    return c.set_error(gl::GL_INVALID_ENUM);
                }
                c.copy_to_target(target, level, internal, offset, x, y, w.min(super::proxy::MAX_TEXTURE_SIZE), 1, border)
            });
            Cmd::Nop
        }
        "glInitNames" => Cmd::InitNames,
        "glPushName" => Cmd::PushName(a.u(0)),
        "glPopName" => Cmd::PopName,
        "glLoadName" => Cmd::LoadName(a.u(0)),
        "glPassThrough" => Cmd::PassThrough(a.f(0)),
        "glEdgeFlag" => Cmd::EdgeFlag(a.u(0) & 0xFF != 0),
        "glEdgeFlagv" => Cmd::EdgeFlag(memory.read_bytes_at(a.p(0), 1).and_then(|b| b.first().copied()).unwrap_or(1) != 0),
        "glClipPlane" => {
            let bytes = memory.read_bytes_at(a.p(1), 32).unwrap_or_default();
            let equation: [f64; 4] = core::array::from_fn(|i| bytes.get(i * 8..i * 8 + 8).map_or(0.0, |b| f64::from_le_bytes(b.try_into().unwrap_or([0; 8]))));
            Cmd::ClipPlane(a.u(0), equation)
        }
        "glMapGrid1d" | "glMapGrid1f" => Cmd::MapGrid((a.i(0), a.f(1), a.f(2)), None),
        "glMapGrid2d" | "glMapGrid2f" => Cmd::MapGrid((a.i(0), a.f(1), a.f(2)), Some((a.i(3), a.f(4), a.f(5)))),
        "glEvalMesh1" => Cmd::EvalMesh1(a.u(0), a.i(1), a.i(2)),
        "glEvalMesh2" => Cmd::EvalMesh2(a.u(0), (a.i(1), a.i(2)), (a.i(3), a.i(4))),
        "glEvalPoint1" => Cmd::EvalPoint(a.i(0), None),
        "glEvalPoint2" => Cmd::EvalPoint(a.i(0), Some(a.i(1))),
        "glHint"
        | "glIndexMask" | "glClearIndex"
        | "glPrioritizeTextures" => {
            if trace() {
                eprintln!("[gl] {name}: no effect");
            }
            Cmd::Nop
        }
        _ => return None,
    })
}
