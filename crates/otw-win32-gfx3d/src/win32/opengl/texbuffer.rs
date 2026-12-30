//! Texture buffer objects (OpenGL 3.1, #2962): a texture of the target
//! GL_TEXTURE_BUFFER has no image of its own; glTexBuffer attaches a
//! buffer object to it, and a `samplerBuffer` reads that buffer's bytes
//! as elements of the internal format given, by `texelFetch` with one
//! index. Nothing is copied: a draw reads the buffer as it is then
//! ([`View`]), so data put into the buffer after glTexBuffer is seen, as
//! OpenGL has it.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{context::Context, glsl::{Linked, SamplerKind}, objects::Objects};

pub const GL_TEXTURE_BUFFER: u32 = 0x8C2A;
pub const GL_MAX_TEXTURE_BUFFER_SIZE: u32 = 0x8C2B;
pub const GL_TEXTURE_BINDING_BUFFER: u32 = 0x8C2C;
pub const GL_TEXTURE_BUFFER_DATA_STORE_BINDING: u32 = 0x8C2D;
/// The most elements a buffer texture has (what GL_MAX_TEXTURE_BUFFER_SIZE
/// says): 2^27, the number common drivers give.
pub const MAX_ELEMENTS: u32 = 1 << 27;

/// How an element's components are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    /// 32-bit floats.
    Float,
    /// 32-bit integers, signed or not (their bits either way).
    Int32,
    /// Bytes read as 0 to 1.
    Unorm8,
    /// Bytes and 16-bit words as integers.
    Uint8,
    Sint8,
    Uint16,
    Sint16,
}

/// An internal format glTexBuffer takes: components an element, and how
/// each is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub components: u8,
    pub component: Component,
}

impl Element {
    /// The format of sized internal format `internal`; None when
    /// glTexBuffer does not take it (GL_INVALID_ENUM).
    pub fn of(internal: u32) -> Option<Element> {
        use Component::*;
        let (components, component) = match internal {
            0x822E => (1, Float),  // GL_R32F
            0x8230 => (2, Float),  // GL_RG32F
            0x8815 => (3, Float),  // GL_RGB32F
            0x8814 => (4, Float),  // GL_RGBA32F
            0x8235 | 0x8236 => (1, Int32), // GL_R32I, GL_R32UI
            0x823B | 0x823C => (2, Int32), // GL_RG32I, GL_RG32UI
            0x8D83 | 0x8D71 => (3, Int32), // GL_RGB32I, GL_RGB32UI
            0x8D82 | 0x8D70 => (4, Int32), // GL_RGBA32I, GL_RGBA32UI
            0x8229 => (1, Unorm8), // GL_R8
            0x822B => (2, Unorm8), // GL_RG8
            0x8058 => (4, Unorm8), // GL_RGBA8
            0x8232 => (1, Uint8),  // GL_R8UI
            0x8238 => (2, Uint8),  // GL_RG8UI
            0x8D7C => (4, Uint8),  // GL_RGBA8UI
            0x8231 => (1, Sint8),  // GL_R8I
            0x8237 => (2, Sint8),  // GL_RG8I
            0x8D8E => (4, Sint8),  // GL_RGBA8I
            0x8234 => (1, Uint16), // GL_R16UI
            0x823A => (2, Uint16), // GL_RG16UI
            0x8D76 => (4, Uint16), // GL_RGBA16UI
            0x8233 => (1, Sint16), // GL_R16I
            0x8239 => (2, Sint16), // GL_RG16I
            0x8D88 => (4, Sint16), // GL_RGBA16I
            _ => return None,
        };
        Some(Element { components, component })
    }

    /// Bytes of one component.
    fn width(self) -> usize {
        match self.component {
            Component::Float | Component::Int32 => 4,
            Component::Uint16 | Component::Sint16 => 2,
            Component::Unorm8 | Component::Uint8 | Component::Sint8 => 1,
        }
    }

    /// Bytes of one element.
    pub fn size(self) -> usize {
        self.width() * usize::from(self.components)
    }

    /// Whether a sampler reads it as floats (else as integers).
    fn float(self) -> bool {
        matches!(self.component, Component::Float | Component::Unorm8)
    }
}

/// What glTexBuffer attached to a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attached {
    pub buffer: u32,
    /// The internal format as given (glGetTexLevelParameter reads it).
    pub internal: u32,
    pub element: Element,
}

/// A buffer's bytes as a buffer texture's elements, for a draw.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    pub data: &'a [u8],
    pub element: Element,
}

impl View<'_> {
    /// How many whole elements the buffer holds.
    pub fn len(&self) -> usize {
        self.data.len() / self.element.size()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// texelFetch: element `index` as a shader register (floats' bits, or
    /// integers), the components the format lacks 0, 0 and 1. Zeros
    /// outside the buffer (undefined in OpenGL).
    #[inline]
    pub fn fetch(&self, index: i32) -> [u32; 4] {
        let e = self.element;
        let size = e.size();
        let Some(bytes) = usize::try_from(index).ok().and_then(|i| self.data.get(i * size..(i + 1) * size)) else { return [0; 4] };
        let one = if e.float() { 1.0f32.to_bits() } else { 1 };
        let mut out = [0, 0, 0, one];
        let width = e.width();
        for (c, slot) in out.iter_mut().enumerate().take(usize::from(e.components)) {
            let b = &bytes[c * width..];
            *slot = match e.component {
                Component::Float | Component::Int32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                Component::Unorm8 => (f32::from(b[0]) / 255.0).to_bits(),
                Component::Uint8 => u32::from(b[0]),
                Component::Sint8 => i32::from(b[0] as i8) as u32,
                Component::Uint16 => u32::from(u16::from_le_bytes([b[0], b[1]])),
                Component::Sint16 => i32::from(i16::from_le_bytes([b[0], b[1]])) as u32,
            };
        }
        out
    }
}

/// glTexBuffer(target, internalformat, buffer): attach `buffer` (0: none)
/// to the buffer texture bound to the active unit.
pub fn tex_buffer(c: &mut Context, target: u32, internal: u32, buffer: u32) {
    if target != GL_TEXTURE_BUFFER {
        return c.set_error(super::context::GL_INVALID_ENUM);
    }
    let Some(element) = Element::of(internal) else { return c.set_error(super::context::GL_INVALID_ENUM) };
    if buffer != 0 && !c.objects.buffers.contains_key(&buffer) {
        return c.set_error(super::context::GL_INVALID_OPERATION);
    }
    let texture = c.bound_to(GL_TEXTURE_BUFFER);
    if buffer == 0 {
        c.objects.texture_buffers.remove(&texture);
    } else {
        c.objects.texture_buffers.insert(texture, Attached { buffer, internal, element });
    }
}

/// The buffer texture `texture`'s elements as they are now; None when it
/// is not one or has no buffer.
pub fn view(objects: &Objects, texture: u32) -> Option<View<'_>> {
    let attached = objects.texture_buffers.get(&texture)?;
    let data = &objects.buffers.get(&attached.buffer)?.data;
    Some(View { data, element: attached.element })
}

/// For each sampler slot of program `linked`, what a `samplerBuffer`
/// there reads: the buffer of the texture `names` has for the slot
/// (`Context::resolve_samplers`). Empty when the program has no such
/// sampler (every other program: nothing is made for a draw).
pub fn views<'a>(objects: &'a Objects, linked: &Linked, names: &[u32; 16]) -> Vec<Option<View<'a>>> {
    let buffer = |k: SamplerKind| matches!(k, SamplerKind::Buffer | SamplerKind::BufferInteger);
    if !linked.layout.samplers.iter().any(|s| buffer(s.kind)) {
        return Vec::new();
    }
    let mut out = vec![None; linked.layout.sampler_slots as usize];
    for s in linked.layout.samplers.iter().filter(|s| buffer(s.kind)) {
        for slot in s.index..s.index + s.count {
            if let (Some(to), Some(&name)) = (out.get_mut(slot as usize), names.get(slot as usize)) {
                *to = view(objects, name);
            }
        }
    }
    out
}
