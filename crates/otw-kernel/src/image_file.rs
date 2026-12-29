//! A program's image read from its file in parts (#2853).
//!
//! An Electron program is 240 MiB and starts eight processes of itself.
//! Each read the whole file into a list of its own, laid it out in another
//! and kept both while it ran, next to the pages its code runs in. Of such
//! an image only the headers, the import and export tables and the
//! resources are held; the rest is read from the file, kept open, where it
//! is laid out ([`crate::lazy_pages`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use crate::lazy_pages::ImageViewSource;
use crate::loader::{LoadError, MAP_WINDOW};
use crate::memory::PageSource;
use crate::pe::{PeError, PeImage, ReadAt};

/// The file an image is read from in parts ([`PeImage::parts`]).
#[derive(Clone)]
pub struct InParts {
    file: Arc<dyn ReadAt>,
    /// What tells the file, as it is now, from every other.
    identity: Arc<str>,
    /// The headers and resources as an image of their own, which
    /// `resources` reads.
    resources: Arc<PeImage>,
}

impl core::fmt::Debug for InParts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "InParts({}, {} bytes)", self.identity, self.file.len())
    }
}

impl ReadAt for InParts {
    fn len(&self) -> u64 {
        self.file.len()
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        self.file.read_at(offset, buffer)
    }
}

impl InParts {
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub(crate) fn resources(&self) -> &PeImage {
        &self.resources
    }
}

/// The image of the program (or DLL) `file`, read in parts: its headers,
/// tables and resources now. `identity` tells the file, as it is, from
/// every other. Err also when its resources cannot be read by themselves:
/// it is then read whole.
pub fn parse(file: Arc<dyn ReadAt>, identity: &str) -> Result<PeImage, PeError> {
    let mut image = PeImage::parse_file(&*file)?;
    let resources = crate::resources::resources_only(file.len(), &mut |offset, buffer| file.read_at(offset, buffer));
    let resources = PeImage::parse(resources.ok_or(PeError::TruncatedHeader("resources"))?)?;
    image.parts = Some(InParts { file, identity: identity.into(), resources: Arc::new(resources) });
    Ok(image)
}

/// Where the pages of `image` (read in parts, `image.parts`) come from as
/// it lies at its `image_base`: the bytes `loader::map_image` lays out from
/// a whole file. None for an image not read in parts, or one that runs
/// above 4 GiB (`PeImage::high_base`).
pub fn source(name: &str, image: &PeImage) -> Result<Option<ImageViewSource>, LoadError> {
    let Some(parts) = image.parts.clone() else { return Ok(None) };
    let mut linked = image.clone();
    if !linked.is64 {
        // (`ImageViewSource` takes a 32-bit image where it was linked.)
        linked.image_base = linked.preferred_base as u32;
    }
    ImageViewSource::laid_out(name, &linked, image.image_base, Box::new(parts))
}

/// `image`, read in parts, laid out in memory as `loader::map_image` lays
/// out one read whole.
pub fn lay_out(name: &str, image: &PeImage) -> Result<Vec<u8>, LoadError> {
    let no_memory = || LoadError::NoMemory(name.to_owned());
    let source = source(name, image)?.ok_or_else(no_memory)?;
    let mut memory = crate::sized::zeroed(image.size_of_image as usize).ok_or_else(no_memory)?;
    for (index, window) in memory.chunks_mut(MAP_WINDOW).enumerate() {
        if !source.fill(index * MAP_WINDOW, window) {
            return Err(no_memory());
        }
    }
    Ok(memory)
}

#[cfg(test)]
#[path = "image_file_tests.rs"]
pub(crate) mod tests;
