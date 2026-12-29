//! Where the pages of a lazily filled [`SharedPages`] come from (#1952,
//! #1953): a DLL's image laid out from its file, or a part of a file
//! mapped as a view, read when a process first touches a page, not when it
//! is mapped.
//!
//! A cold Firefox start on the bare-metal kernel read 510 MB from the
//! disk, 275 MB of it xul.dll (read whole by the loader) and the two
//! omni.ja archives (copied whole into their read-only views); Firefox
//! touches a part of each. Windows maps an image or a view and reads a
//! page when it is touched. Here the kernel's page fault (and its own
//! reads and writes of a process's memory) fills a page and the rest of
//! its run ([`crate::memory::FILL_RUN`]) through [`SharedPages::page`],
//! which asks the range's source.
//!
//! [`SharedPages`]: crate::memory::SharedPages
//! [`SharedPages::page`]: crate::memory::SharedPages::page

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::loader::{ImageLayout, LoadError};
use crate::memory::{PageAccess, PageSource};
use crate::pe::{PeImage, ReadAt};

#[cfg(test)]
mod tests;

/// The pages of a PE image at a base, laid out from its file and
/// relocated a run at a time: the bytes `loader::map_image_into` writes
/// there (one [`ImageLayout`]).
pub struct ImageSource {
    file: Box<dyn ReadAt>,
    layout: ImageLayout,
}

impl ImageSource {
    /// `image` (parsed from `file`) at `base`: its relocation table read
    /// now if it moved, nothing else of it.
    pub fn new(name: &str, image: &PeImage, base: u32, file: Box<dyn ReadAt>) -> Result<Self, LoadError> {
        let len = file.len();
        let layout = ImageLayout::new(name, image, base, len, &mut |at, out| file.read_at(at, out))?;
        Ok(Self { file, layout })
    }

    /// Its size in memory.
    pub fn size(&self) -> usize {
        self.layout.size()
    }
}

impl PageSource for ImageSource {
    fn fill(&self, offset: usize, out: &mut [u8]) -> bool {
        let Some(bytes) = self.layout.window(offset, offset + out.len(), &mut |at, buffer| self.file.read_at(at, buffer)) else {
            return false;
        };
        out[..bytes.len()].copy_from_slice(&bytes);
        true
    }
}

/// The pages of a view of an executable's file mapped as an image
/// (CreateFileMapping's SEC_IMAGE) at `base`: the bytes
/// `loader::map_image` lays out there, its header naming that base, read
/// from the file a run at a time (#1973: Firefox maps its 172 MB xul.dll
/// so at every start, and the whole file was read twice and laid out).
pub struct ImageViewSource {
    image: ImageSource,
    /// A 32-bit image moved: the header's ImageBase, and the new base.
    base_field: Option<(usize, [u8; 4])>,
}

impl ImageViewSource {
    /// `image` (parsed from `file`, at the base it was linked for) laid out
    /// at `base`. None where `map_image` would lay it out otherwise (a
    /// 64-bit image left at a base above 4 GiB, `PeImage::high_base`).
    pub fn new(name: &str, image: &PeImage, base: u32, file: Box<dyn ReadAt>) -> Option<Self> {
        Self::laid_out(name, image, base, file).ok().flatten()
    }

    /// [`Self::new`], with what is wrong with an image that cannot be laid
    /// out (its file cannot be read, no memory).
    pub fn laid_out(name: &str, image: &PeImage, base: u32, file: Box<dyn ReadAt>) -> Result<Option<Self>, LoadError> {
        let mut at = image.clone();
        if at.is64 {
            // (Its layout names the base it is moved to: `image_base`.)
            at.image_base = base;
            if at.high_base().is_some() {
                return Ok(None);
            }
        }
        let moved = !image.is64 && image.preferred_base != u64::from(base);
        let base_field = moved
            .then(|| {
                let pe = image.bytes.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)?;
                Some((pe + 24 + 28, base.to_le_bytes()))
            })
            .flatten();
        Ok(Some(Self { image: ImageSource::new(name, &at, base, file)?, base_field }))
    }
}

impl PageSource for ImageViewSource {
    fn fill(&self, offset: usize, out: &mut [u8]) -> bool {
        if !self.image.fill(offset, out) {
            return false;
        }
        if let Some((at, value)) = self.base_field {
            for (i, byte) in value.iter().enumerate() {
                if let Some(slot) = (at + i).checked_sub(offset).and_then(|i| out.get_mut(i)) {
                    *slot = *byte;
                }
            }
        }
        true
    }
}

/// `length` bytes of a file from `offset`: a view of it. Past the end of
/// the file and past the view's length its pages are zeros.
pub struct FileRangeSource {
    file: Box<dyn ReadAt>,
    offset: u64,
    length: usize,
}

impl FileRangeSource {
    pub fn new(file: Box<dyn ReadAt>, offset: u64, length: usize) -> Self {
        Self { file, offset, length }
    }
}

impl PageSource for FileRangeSource {
    fn fill(&self, at: usize, out: &mut [u8]) -> bool {
        let wanted = out.len().min(self.length.saturating_sub(at));
        // What the file has there (it may be shorter than the view).
        let start = self.offset + at as u64;
        let there = (self.file.len().saturating_sub(start) as usize).min(wanted);
        there == 0 || self.file.read_at(start, &mut out[..there]) == there
    }
}

/// The rights the subsystem gave the pages of a lazily filled range, kept
/// for the pages not mapped yet (`set_page_access` changes only mapped
/// pages' entries): applied when a page is mapped. Every page is
/// [`PageAccess::ReadWrite`] (copy-on-write) until told otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRights {
    rights: Vec<PageAccess>,
}

impl PageRights {
    /// For a range of `pages` pages.
    pub fn new(pages: usize) -> Self {
        Self { rights: vec![PageAccess::ReadWrite; pages] }
    }

    /// The pages of [va, va + size) in the range (mapped from `start`)
    /// given `access`; what lies outside it is not the range's.
    pub fn set(&mut self, start: u64, va: u64, size: u64, access: PageAccess) {
        let end = va.saturating_add(size);
        let first = (va.max(start) - start) / 0x1000;
        let last = (end.saturating_sub(start).saturating_add(0xFFF) / 0x1000).min(self.rights.len() as u64);
        for index in first..last {
            self.rights[index as usize] = access;
        }
    }

    /// Page `index`'s rights.
    pub fn get(&self, index: usize) -> PageAccess {
        self.rights.get(index).copied().unwrap_or(PageAccess::ReadWrite)
    }
}
