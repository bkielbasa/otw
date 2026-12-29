//! A process's static thread-local storage templates (`__declspec(thread)`
//! data), by TLS index: what each thread gets a copy of. A DLL loaded
//! while the process runs adds one, and gives its index back when it is
//! unloaded (#2599), as on Windows: a plug-in loaded and freed a hundred
//! times has one index and one block in each thread, not a hundred.
//!
//! The blocks the threads have stay theirs when an index is given back: the
//! next DLL whose data fits takes the index with its blocks, written anew.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Where a new template went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// A new index: every thread needs a longer array and a block.
    New(u32),
    /// An index given back before: every thread has a block there, to be
    /// written with these bytes.
    Again(u32, Vec<u8>),
}

/// The templates, by index.
#[derive(Clone, Debug, Default)]
pub struct Templates {
    list: Vec<Vec<u8>>,
    /// The indexes given back.
    free: Vec<u32>,
}

impl Templates {
    pub const fn new() -> Self {
        Self { list: Vec::new(), free: Vec::new() }
    }

    /// The templates, those given back as zeros (a new thread has a block
    /// for each, so that its index can be given out again).
    pub fn list(&self) -> &[Vec<u8>] {
        &self.list
    }

    /// `template` is a DLL's that was loaded.
    pub fn add(&mut self, template: &[u8]) -> Added {
        let fits = |index: &u32| self.list[*index as usize].len() >= template.len();
        if let Some(at) = self.free.iter().position(fits) {
            let index = self.free.swap_remove(at);
            let kept = &mut self.list[index as usize];
            kept.fill(0);
            kept[..template.len()].copy_from_slice(template);
            return Added::Again(index, kept.clone());
        }
        self.list.push(template.to_vec());
        Added::New(self.list.len() as u32 - 1)
    }

    /// The DLL with index `index` was unloaded.
    pub fn remove(&mut self, index: u32) {
        if let Some(kept) = self.list.get_mut(index as usize).filter(|_| !self.free.contains(&index)) {
            kept.fill(0);
            self.free.push(index);
        }
    }
}

impl From<Vec<Vec<u8>>> for Templates {
    fn from(list: Vec<Vec<u8>>) -> Self {
        Self { list, free: Vec::new() }
    }
}

#[cfg(test)]
#[path = "tls_templates_tests.rs"]
mod tests;
